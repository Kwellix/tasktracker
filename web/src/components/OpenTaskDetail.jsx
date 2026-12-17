// Detail overlay for tasks opened from the all-projects List view (/tasks/open/:id).
// Loads the task independently of the loaded list pages and adapts the shared TaskDetailSheet.
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { toast } from 'sonner';
import { api } from '../api';
import { useBoard } from '../store';
import { subscribeChanges } from '../changeBus';
import { createRequestGate, isAbort } from '../requestGate';
import { withHidden } from '../fieldVisibility';
import { isOpenTask, mergeServerTask } from '../openTasks';
import { closeOpenTaskDetail } from '../router';
import { TaskDetailSheet } from './TaskDetail';

/** Fetch one open task's detail by id; stays current while changes arrive on the live stream. */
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
        const { task, project, columns } = await api.taskDetail(id, signal);
        if (gate.isCurrent(token)) setView(isOpenTask(task, columns) ? { kind: 'task', task, project, columns } : { kind: 'unavailable', id });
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

export function OpenTaskDetail({ route, listRefresh, projects, readOnly, lastCardRef }) {
  const { view, setView, reload } = useTaskDetail(route?.taskId ?? null, route?.invalid ?? false);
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

  const after = useCallback(() => {
    listRefresh();
    reload({ silent: true });
  }, [listRefresh, reload]);

  const caps = useMemo(() => {
    const id = route?.taskId;
    if (id == null) return null;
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
          listRefresh();
          return task;
        } catch (err) {
          for (const k of keys) if (pendingKeys.current.get(`${id}:${k}`) === seq) pendingKeys.current.delete(`${id}:${k}`);
          throw err;
        }
      },
      moveToColumn: (columnId) => run(() => api.moveTask(id, columnId, 0)).then(after),
      startTimer: () => run(() => api.startTimer(id)).then(apply),
      stopTimer: () => run(() => api.stopTimer(id)).then(apply),
      addSubtask: (title) => run(() => api.addSubtask(id, title)).then(() => reload({ silent: true })),
      updateSubtask: (sid, patch) => run(() => api.updateSubtask(sid, patch)).then(() => reload({ silent: true })),
      reorderSubtask: (sid, index) => run(() => api.updateSubtask(sid, { index })).then(() => reload({ silent: true })),
      deleteSubtask: (sid) => run(() => api.deleteSubtask(sid)).then(() => reload({ silent: true })),
      async archive() {
        await run(() => api.updateTask(id, { archived: true }));
        toast(`Archived “${view?.task?.title ?? 'task'}”`);
        listRefresh();
        refreshProjects();
        closeOpenTaskDetail();
      },
      async remove() {
        await run(() => api.deleteTask(id));
        listRefresh();
        refreshProjects();
        closeOpenTaskDetail();
      },
      async moveToProject(projectId) {
        await run(() => api.moveTaskToProject(id, projectId));
        refreshProjects();
        after();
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
        } catch (err) {
          if (pendingVis.current.get(key) === hidden) pendingVis.current.delete(key);
          setView((v) => (v?.kind === 'task' ? { ...v, task: { ...v.task, hiddenFields: withHidden(v.task.hiddenFields, field, wasHidden) } } : v));
          toast.error(`Couldn’t change whether this field is hidden: ${err.message}`);
          throw err;
        }
      },
      refreshProjects,
      refreshTags: () => useBoard.getState().refreshTags(),
      refreshTask: () => reload({ silent: true }),
    };
    function refreshProjects() {
      useBoard.getState().loadHome();
    }
  }, [route?.taskId, view?.task?.title, view?.task?.hiddenFields, listRefresh, after, reload, setView, applyServerTask]);

  const detailView =
    view?.kind === 'unavailable'
      ? { ...view, onBack: closeOpenTaskDetail, backLabel: 'Back to open tasks' }
      : view?.kind === 'error'
        ? { ...view, onRetry: () => reload() }
        : view;

  return (
    <TaskDetailSheet
      open={route?.taskId != null || !!route?.invalid}
      onClose={closeOpenTaskDetail}
      view={detailView}
      caps={caps}
      projects={projects}
      readOnly={readOnly}
      onCloseAutoFocus={(e) => {
        e.preventDefault();
        const target = lastCardRef?.current?.isConnected ? lastCardRef.current : document.querySelector('header h1');
        target?.focus?.();
      }}
    />
  );
}
