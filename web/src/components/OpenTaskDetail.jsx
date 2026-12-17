// Detail overlay for tasks opened from any /p/all view (/p/all?task=:id).
// Loads the task with its own project and columns, independently of the all-board snapshot.
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { toast } from 'sonner';
import { api } from '../api';
import { useBoard } from '../store';
import { useOfflineState } from '../offline';
import { subscribeChanges } from '../changeBus';
import { createRequestGate, isAbort } from '../requestGate';
import { withHidden } from '../fieldVisibility';
import { mergeServerTask } from '../openTasks';
import { closeAllTaskDetail, useAllTaskRoute } from '../router';
import { TaskDetailSheet } from './TaskDetail';

/** Fetch one task's detail by id; stays current while changes arrive on the live stream. */
export function useTaskDetail(taskId, invalid) {
  const [view, setView] = useState(null);
  const gate = useMemo(() => createRequestGate(), []);
  const idRef = useRef(taskId);
  idRef.current = taskId;

  const load = useCallback(
    async ({ silent = false } = {}) => {
      const id = idRef.current;
      if (id == null) return;
      const { token, signal } = gate.begin();
      if (!silent) setView({ kind: 'loading', id });
      try {
        const { task, project, columns } = await api.taskContext(id, signal);
        if (gate.isCurrent(token)) setView({ kind: 'task', task, project, columns });
      } catch (err) {
        if (isAbort(err) || !gate.isCurrent(token)) return;
        setView(err.status === 404 ? { kind: 'unavailable', id } : silent ? (v) => v : { kind: 'error', id, message: err.message });
      }
    },
    [gate]
  );

  useEffect(() => {
    if (taskId == null) {
      gate.cancel();
      setView(invalid ? { kind: 'unavailable', id: null } : null);
      return;
    }
    load();
    const off = subscribeChanges(() => load({ silent: true }));
    return () => (off(), gate.cancel());
  }, [taskId, invalid, load, gate]);

  return { view, setView, reload: load };
}

export function OpenTaskDetail() {
  const route = useAllTaskRoute();
  const { view, setView, reload } = useTaskDetail(route?.taskId ?? null, route?.invalid ?? false);
  const projects = useBoard((s) => s.projects);
  const readOnly = useOfflineState().offline;
  const pendingKeys = useRef(new Map()); // `${taskId}:${field}` -> write sequence
  const pendingVis = useRef(new Map()); // `${taskId}:${field}` -> desired hidden flag
  const writeSeq = useRef(0);

  /** Apply the server's task without discarding unrelated edits that are still in flight. */
  const applyServerTask = useCallback((task) => {
    setView((v) => {
      if (v?.kind !== 'task' || v.task.id !== task.id) return v;
      const prefix = `${task.id}:`;
      const fields = [...pendingKeys.current.keys()].filter((k) => k.startsWith(prefix)).map((k) => k.slice(prefix.length));
      let merged = mergeServerTask(v.task, task, fields);
      let hidden = merged.hiddenFields || [];
      for (const [k, desired] of pendingVis.current) {
        if (k.startsWith(prefix)) hidden = withHidden(hidden, k.slice(prefix.length), desired);
      }
      merged = { ...merged, hiddenFields: hidden };
      return { ...v, task: merged };
    });
  }, [setView]);

  /** Mirror single-task edits into the all-projects snapshot so the list/board behind stays current. */
  const patchStoreTask = useCallback((task, projectId) => {
    useBoard.setState((s) => {
      if (s.projectId !== 'all') return {};
      const existing = s.tasks.find((t) => t.id === task.id);
      if (task.archived) return { tasks: s.tasks.filter((t) => t.id !== task.id) };
      const col = s.columns.find((c) => c.id === task.columnId);
      const pid = task.projectId ?? existing?.projectId ?? projectId ?? col?.projectId ?? null;
      return {
        tasks: existing
          ? s.tasks.map((t) => (t.id === task.id ? { ...t, ...task, projectId: pid } : t))
          : [...s.tasks, { ...task, projectId: pid }],
      };
    });
  }, []);

  const refreshStore = useCallback(() => useBoard.getState().load(), []);
  const after = useCallback(() => {
    refreshStore();
    reload({ silent: true });
  }, [refreshStore, reload]);

  const caps = useMemo(() => {
    const id = route?.taskId;
    if (id == null) return null;
    const projectId = view?.project?.id;
    const run = async (fn) => {
      try {
        return await fn();
      } catch (err) {
        toast.error(err.message);
        throw err;
      }
    };
    const apply = (task) => applyServerTask(task);
    return {
      async updateTask(patch) {
        const keys = Object.keys(patch);
        const seq = ++writeSeq.current;
        for (const k of keys) pendingKeys.current.set(`${id}:${k}`, seq);
        try {
          const task = await run(() => api.updateTask(id, patch));
          for (const k of keys) if (pendingKeys.current.get(`${id}:${k}`) === seq) pendingKeys.current.delete(`${id}:${k}`);
          apply(task);
          patchStoreTask(task, projectId);
          return task;
        } catch (err) {
          for (const k of keys) if (pendingKeys.current.get(`${id}:${k}`) === seq) pendingKeys.current.delete(`${id}:${k}`);
          throw err;
        }
      },
      moveToColumn: (columnId) => run(() => api.moveTask(id, columnId, 0)).then(after),
      startTimer: () => run(() => api.startTimer(id)).then((task) => (apply(task), patchStoreTask(task, projectId))),
      stopTimer: () => run(() => api.stopTimer(id)).then((task) => (apply(task), patchStoreTask(task, projectId))),
      addSubtask: (title) => run(() => api.addSubtask(id, title)).then(after),
      updateSubtask: (sid, patch) => run(() => api.updateSubtask(sid, patch)).then(after),
      reorderSubtask: (sid, index) => run(() => api.updateSubtask(sid, { index })).then(after),
      deleteSubtask: (sid) => run(() => api.deleteSubtask(sid)).then(after),
      async archive() {
        await run(() => api.updateTask(id, { archived: true }));
        toast(`Archived “${view?.task?.title ?? 'task'}”`);
        patchStoreTask({ ...view.task, archived: true }, projectId);
        refreshStore();
        closeAllTaskDetail();
      },
      async remove() {
        await run(() => api.deleteTask(id));
        refreshStore();
        closeAllTaskDetail();
      },
      async moveToProject(nextProjectId) {
        await run(() => api.moveTaskToProject(id, nextProjectId));
        refreshStore();
        reload({ silent: true });
      },
      async setFieldHidden(field, hidden) {
        const wasHidden = !!view?.task?.hiddenFields?.includes(field);
        const key = `${id}:${field}`;
        pendingVis.current.set(key, hidden);
        setView((v) => (v?.kind === 'task' ? { ...v, task: { ...v.task, hiddenFields: withHidden(v.task.hiddenFields, field, hidden) } } : v));
        try {
          const task = await api.setFieldVisibility(id, field, hidden);
          if (pendingVis.current.get(key) === hidden) pendingVis.current.delete(key);
          apply(task);
          // visibility belongs to the project: mirror it across that project's cards in the snapshot
          useBoard.setState((s) => ({
            tasks: s.tasks.map((t) => {
              const col = s.columns.find((c) => c.id === t.columnId);
              return (t.projectId ?? col?.projectId) === projectId ? { ...t, hiddenFields: task.hiddenFields } : t;
            }),
          }));
        } catch (err) {
          if (pendingVis.current.get(key) === hidden) pendingVis.current.delete(key);
          setView((v) => (v?.kind === 'task' ? { ...v, task: { ...v.task, hiddenFields: withHidden(v.task.hiddenFields, field, wasHidden) } } : v));
          toast.error(`Couldn’t change whether this field is hidden: ${err.message}`);
          throw err;
        }
      },
      refreshProjects: refreshStore,
      refreshTags: () => useBoard.getState().refreshTags(),
      refreshTask: () => reload({ silent: true }),
    };
  }, [route?.taskId, view?.task, view?.project?.id, view?.task?.hiddenFields, after, reload, applyServerTask, patchStoreTask, refreshStore]);

  const detailView =
    view?.kind === 'unavailable'
      ? { ...view, onBack: closeAllTaskDetail, backLabel: 'Back to all projects' }
      : view?.kind === 'error'
        ? { ...view, onRetry: () => reload() }
        : view;

  return (
    <TaskDetailSheet
      open={route?.taskId != null || !!route?.invalid}
      onClose={closeAllTaskDetail}
      view={detailView}
      caps={caps}
      projects={projects}
      readOnly={readOnly}
      onCloseAutoFocus={(e) => {
        e.preventDefault();
        document.querySelector('header h1')?.focus?.();
      }}
    />
  );
}
