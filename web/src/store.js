import { create } from 'zustand';
import { toast } from 'sonner';
import { api } from './api';
import { syncThemeColor } from './pwa';
import { REPEATS } from '../../shared/repeat.js';
import { emitChange } from './changeBus';
import { FIELD_LABELS, withHidden } from './fieldVisibility';
import { keepPendingHidden, keepPendingHiddenAll, visibility } from './visibility';

const sortByPos = (a, b) => a.position - b.position;
const replaceTask = (tasks, task) => tasks.map((t) => (t.id === task.id ? task : t));
const patchTask = (tasks, id, patch) => tasks.map((t) => (t.id === id ? { ...t, ...patch } : t));
const ALL_PROJECT = { id: 'all', name: 'All projects', icon: null, archived: false };

/** Set by the agent inbox to announce requests that arrive while the app is open. */
let onNewProposal = null;
export const setProposalListener = (fn) => (onNewProposal = fn);

export const useBoard = create((set, get) => {
  /** Apply a change locally, send it, then reconcile with the server's answer (or roll back by reloading). */
  async function optimistic(apply, call, reconcile) {
    if (apply) set(apply(get()));
    try {
      const res = await call();
      if (reconcile) set(reconcile(get(), res));
      return res;
    } catch (err) {
      toast.error(err.message);
      get().load();
      throw err;
    }
  }

  // All-projects tasks need their project id for badges and scoping; board responses omit it, so
  // derive it from the task's column (or keep the explicit one the all-board payload carries).
  const withProject = (s, task) => {
    if (s.projectId !== 'all' || task == null) return task;
    const col = s.columns.find((c) => c.id === task.columnId);
    return { ...task, projectId: task.projectId ?? col?.projectId ?? null };
  };
  const reconcileTask = (s, raw) => {
    const task = withProject(s, raw);
    const current = s.tasks.find((t) => t.id === task.id);
    return {
      tasks: task.archived
        ? s.tasks.filter((t) => t.id !== task.id)
        : current
          ? replaceTask(s.tasks, keepPendingHidden(current, task))
          : [...s.tasks, task],
    };
  };

  return {
    // current route: null = home page, otherwise the open project's id
    projectId: null,
    // which project/scope the rendered project data belongs to (project id or 'all')
    dataProjectId: null,
    // true while switching from one loaded project to another; the old view stays until the new board arrives
    switching: false,
    project: null,
    columns: [],
    tasks: [],
    loaded: false,
    // home page
    projects: [],
    dueSoon: [],
    homeLoaded: false,
    query: '',
    dueFilter: 'all', // all | overdue | week
    // every tag with its colour and usage; board and home filters hold lower-cased names
    tags: [],
    tagFilter: [],
    homeTagFilter: [],
    // how a project is shown ('board' | 'list' | 'timeline' | 'calendar') and how the home page lists projects ('cards' | 'timeline')
    view: ['list', 'timeline', 'calendar'].includes(localStorage.getItem('tt-view')) ? localStorage.getItem('tt-view') : 'board',
    homeView: localStorage.getItem('tt-home-view') === 'timeline' ? 'timeline' : 'cards',
    homeSort: localStorage.getItem('tt-home-sort') === 'priority' ? 'priority' : 'custom',
    selectedId: null,
    dragging: false,
    quickAddColumn: null,
    theme: document.documentElement.dataset.theme || 'paper',

    /** Reload whatever is on screen: the home page or the open project's board. `notify: false` for a route switch. */
    async load({ notify = true } = {}) {
      const { projectId, dragging } = get();
      if (notify) emitChange();
      get().loadProposals();
      if (dragging) return;
      if (projectId == null) return get().loadHome();
      if (projectId === 'all') {
        try {
          const { project, projects, columns, tasks, tags } = await api.allBoard();
          if (!get().dragging && get().projectId === 'all') {
            const same = get().dataProjectId === 'all';
            set({
              project: project ?? ALL_PROJECT,
              projects,
              columns,
              tasks: same ? keepPendingHiddenAll(get().tasks, tasks) : tasks,
              tags,
              loaded: true,
              dataProjectId: 'all',
              switching: false,
              ...(same ? {} : { query: '', dueFilter: 'all', tagFilter: [] }),
            });
          }
        } catch (err) {
          toast.error(`Could not load tasks: ${err.message}`);
          if (get().projectId === 'all') set({ switching: false, loaded: false, dataProjectId: null, project: null, columns: [], tasks: [] });
        }
        return;
      }
      try {
        const { project, columns, tasks, tags } = await api.board(projectId);
        if (!get().dragging && get().projectId === projectId) {
          const same = get().dataProjectId === projectId;
          set({
            project,
            columns,
            tasks: same ? keepPendingHiddenAll(get().tasks, tasks) : tasks,
            tags,
            loaded: true,
            dataProjectId: projectId,
            switching: false,
            ...(same ? {} : { query: '', dueFilter: 'all', tagFilter: [] }),
          });
        }
      } catch (err) {
        if (err.status === 404) return get().openProject(null);
        toast.error(`Could not load board: ${err.message}`);
        if (get().projectId === projectId) set({ switching: false, loaded: false, dataProjectId: null, project: null, columns: [], tasks: [] });
      }
    },

    // ---------- agent requests (MCP changes waiting for approval) ----------

    proposals: [],
    proposalsLoaded: false,
    async loadProposals() {
      try {
        const next = await api.proposals();
        const { proposals: prev, proposalsLoaded } = get();
        set({ proposals: next, proposalsLoaded: true });
        // a gentle nudge for requests that arrived while the app was open
        if (proposalsLoaded) for (const p of next.filter((n) => !prev.some((o) => o.id === n.id))) onNewProposal?.(p);
      } catch {}
    },
    async decideProposal(id, approve, selected) {
      const res = approve ? await api.approveProposal(id, selected) : await api.dismissProposal(id);
      set((s) => ({ proposals: s.proposals.filter((p) => p.id !== id) }));
      get().load();
      return res;
    },

    async loadHome() {
      try {
        const { projects, dueSoon, tags } = await api.home();
        set({ projects, dueSoon, tags, homeLoaded: true });
      } catch (err) {
        toast.error(`Could not load projects: ${err.message}`);
      }
    },

    /** Switch views (called by the router). `id` null = home page. */
    openProject(id) {
      const s = get();
      const selectedId = s.pendingSelect ?? null;
      if (id === s.projectId) {
        if (s.pendingSelect != null) set({ selectedId: s.pendingSelect, pendingSelect: null });
        return s.load({ notify: false });
      }
      if (id == null) {
        set({ projectId: null, dataProjectId: null, switching: false, project: null, columns: [], tasks: [], loaded: false, query: '', dueFilter: 'all', tagFilter: [], quickAddColumn: null, selectedId, pendingSelect: null });
        return get().load({ notify: false });
      }
      // Back/forward to the board that is already rendered: keep it and just revalidate.
      if (s.loaded && s.dataProjectId === id) {
        set({ projectId: id, switching: false, quickAddColumn: null, selectedId, pendingSelect: null });
        return get().load({ notify: false });
      }
      // Project-to-project switch: keep the current screen until the target board arrives so no placeholder flashes.
      if (s.loaded && s.dataProjectId != null) {
        set({ projectId: id, switching: true, quickAddColumn: null, selectedId, pendingSelect: null });
        return get().load({ notify: false });
      }
      set({ projectId: id, dataProjectId: null, switching: false, project: null, columns: [], tasks: [], loaded: false, query: '', dueFilter: 'all', tagFilter: [], quickAddColumn: null, selectedId, pendingSelect: null });
      return get().load({ notify: false });
    },
    pendingSelect: null,

    // ---------- projects ----------

    async createProject(data) {
      const project = await optimistic(null, () => api.createProject(data));
      get().loadHome();
      return project;
    },

    updateProject(id, patch) {
      return optimistic(
        (s) => ({ projects: s.projects.map((p) => (p.id === id ? { ...p, ...patch } : p)), project: s.project?.id === id ? { ...s.project, ...patch } : s.project }),
        () => api.updateProject(id, patch),
        (s, p) => ({ projects: s.projects.map((x) => (x.id === id ? { ...x, ...p } : x)), project: s.project?.id === id ? p : s.project })
      );
    },

    /** dir: -1 / +1 among active projects */
    shiftProject(id, dir) {
      const active = get().projects.filter((p) => !p.archived);
      const i = active.findIndex((p) => p.id === id);
      const j = i + dir;
      if (i < 0 || j < 0 || j >= active.length) return;
      const reordered = [...active];
      [reordered[i], reordered[j]] = [reordered[j], reordered[i]];
      return optimistic(
        (s) => ({ projects: [...reordered, ...s.projects.filter((p) => p.archived)] }),
        () => api.moveProject(id, j)
      );
    },

    /** Drag-and-drop reorder among active projects: put `id` where `overId` is. */
    reorderProject(id, overId) {
      const active = get().projects.filter((p) => !p.archived);
      const from = active.findIndex((p) => p.id === id);
      const to = active.findIndex((p) => p.id === overId);
      if (from < 0 || to < 0 || from === to) return;
      const reordered = [...active];
      reordered.splice(to, 0, reordered.splice(from, 1)[0]);
      return optimistic(
        (s) => ({ projects: [...reordered, ...s.projects.filter((p) => p.archived)] }),
        () => api.moveProject(id, to)
      );
    },

    async deleteProject(id) {
      await optimistic((s) => ({ projects: s.projects.filter((p) => p.id !== id) }), () => api.deleteProject(id));
      get().loadHome();
    },

    setTheme(theme) {
      document.documentElement.dataset.theme = theme;
      localStorage.setItem('tt-theme', theme);
      set({ theme });
      syncThemeColor();
    },
    setQuery: (query) => set({ query }),
    setDueFilter: (dueFilter) => set({ dueFilter }),
    setView(view) {
      localStorage.setItem('tt-view', view);
      set({ view });
    },
    setHomeView(homeView) {
      localStorage.setItem('tt-home-view', homeView);
      set({ homeView });
    },
    setHomeSort(homeSort) {
      localStorage.setItem('tt-home-sort', homeSort);
      set({ homeSort });
    },
    /** Add or remove a tag from the board filter (or the home page's, with `home`). */
    toggleTagFilter(name, home = false) {
      const key = home ? 'homeTagFilter' : 'tagFilter';
      const n = name.toLowerCase();
      set((s) => ({ [key]: s[key].includes(n) ? s[key].filter((x) => x !== n) : [...s[key], n] }));
    },
    clearTagFilter: (home = false) => set({ [home ? 'homeTagFilter' : 'tagFilter']: [] }),

    // ---------- tags ----------

    /** Refresh the tag list (after a task or project gained a tag that may be new). */
    async refreshTags() {
      try {
        set({ tags: await api.tags() });
      } catch {}
    },

    async renameTag(id, name) {
      const old = get().tags.find((t) => t.id === id);
      await optimistic(null, () => api.updateTag(id, { name }));
      // keep filters pointing at the renamed tag
      const swap = (list) => list.map((n) => (n === old?.name.toLowerCase() ? name.trim().replace(/^#+/, '').toLowerCase() : n));
      set((s) => ({ tagFilter: swap(s.tagFilter), homeTagFilter: swap(s.homeTagFilter) }));
      get().load();
    },
    async recolorTag(id, color) {
      await optimistic((s) => ({ tags: s.tags.map((t) => (t.id === id ? { ...t, color } : t)) }), () => api.updateTag(id, { color }));
    },
    async deleteTag(id) {
      const old = get().tags.find((t) => t.id === id);
      await optimistic((s) => ({ tags: s.tags.filter((t) => t.id !== id) }), () => api.deleteTag(id));
      const drop = (list) => list.filter((n) => n !== old?.name.toLowerCase());
      set((s) => ({ tagFilter: drop(s.tagFilter), homeTagFilter: drop(s.homeTagFilter) }));
      get().load();
    },
    select: (selectedId) => set({ selectedId }),
    setDragging: (dragging) => set({ dragging }),
    setQuickAdd: (quickAddColumn) => set({ quickAddColumn }),

    // ---------- tasks ----------

    async createTask(data) {
      const task = await optimistic(null, () => api.createTask(data), reconcileTask);
      return task;
    },

    updateTask(id, patch) {
      return optimistic((s) => ({ tasks: patchTask(s.tasks, id, patch) }), () => api.updateTask(id, patch), reconcileTask);
    },

    /** index = position among the column's active tasks, excluding the moved one */
    moveTask(id, columnId, index) {
      return optimistic(
        (s) => {
          const siblings = s.tasks.filter((t) => t.columnId === columnId && t.id !== id).sort(sortByPos);
          const before = siblings[index - 1]?.position;
          const after = siblings[index]?.position;
          const position = before == null && after == null ? 1024 : before == null ? after - 1024 : after == null ? before + 1024 : (before + after) / 2;
          const projectId = s.columns.find((c) => c.id === columnId)?.projectId;
          return { tasks: patchTask(s.tasks, id, { columnId, position, ...(s.projectId === 'all' && projectId != null ? { projectId } : {}) }) };
        },
        () => api.moveTask(id, columnId, index),
        reconcileTask
      );
    },

    async completeTask(id) {
      const s = get();
      const task = s.tasks.find((t) => t.id === id);
      const taskCol = s.columns.find((c) => c.id === task?.columnId);
      const sameProject = (c) => taskCol?.projectId == null || c.projectId === taskCol.projectId;
      const doneCol = s.columns.find((c) => c.isDone && !c.hidden && sameProject(c)) || s.columns.find((c) => c.isDone && sameProject(c));
      if (!task) return;
      if (!doneCol) return toast('No “done” column yet', { description: 'Open a column’s ⋯ menu and choose “Mark as done column”.' });
      const from = task.columnId;
      const fromIndex = tasksForColumn(s.tasks, from).findIndex((t) => t.id === id);
      await get().moveTask(id, doneCol.id, 0);
      toast.success(`Done — ${task.title}`, {
        description: task.repeat && !s.columns.find((c) => c.id === from)?.isDone ? `It repeats ${REPEATS[task.repeat].label.toLowerCase()}, so the next one is on the board.` : undefined,
        action: { label: 'Undo', onClick: () => get().moveTask(id, from, fromIndex) },
      });
    },

    async archiveTask(id) {
      const task = get().tasks.find((t) => t.id === id);
      await optimistic((s) => ({ tasks: s.tasks.filter((t) => t.id !== id), selectedId: s.selectedId === id ? null : s.selectedId }), () => api.updateTask(id, { archived: true }));
      toast(`Archived “${task?.title ?? 'task'}”`, { action: { label: 'Undo', onClick: () => get().restoreTask(id) } });
    },

    /** Send a task to another project (same-named column when there is one). It leaves this board. */
    async moveTaskToProject(id, projectId) {
      const s = get();
      const task = s.tasks.find((t) => t.id === id);
      const from = task?.columnId;
      const fromIndex = tasksForColumn(s.tasks, from).findIndex((t) => t.id === id);
      const target = s.projects.find((p) => p.id === projectId);
      const moved = await optimistic(
        s.projectId === 'all' ? null : (s) => ({ tasks: s.tasks.filter((t) => t.id !== id), selectedId: s.selectedId === id ? null : s.selectedId }),
        () => api.moveTaskToProject(id, projectId)
      );
      if (get().projectId === 'all') get().load();
      else get().loadHome();
      toast.success(`Moved “${moved.title}” to ${target?.name ?? 'another project'}`, {
        action: { label: 'Undo', onClick: () => get().moveTask(id, from, fromIndex) },
      });
    },

    restoreTask(id) {
      return optimistic(null, () => api.updateTask(id, { archived: false }), reconcileTask);
    },

    async deleteTask(id) {
      await optimistic((s) => ({ tasks: s.tasks.filter((t) => t.id !== id), selectedId: s.selectedId === id ? null : s.selectedId }), () => api.deleteTask(id));
    },

    /** Hide or restore an optional detail field across the project; the task id anchors the request. */
    setFieldHidden(taskId, field, hidden) {
      const s = get();
      const target = s.tasks.find((t) => t.id === taskId);
      const targetPid = target?.projectId ?? s.columns.find((c) => c.id === target?.columnId)?.projectId;
      const was = !!target?.hiddenFields?.includes(field);
      const inProject = (state, t) =>
        state.projectId !== 'all' || (t.projectId ?? state.columns.find((c) => c.id === t.columnId)?.projectId) === targetPid;
      return visibility.request(taskId, field, hidden, was, {
        apply: (f, h) => set((state) => ({ tasks: state.tasks.map((t) => (inProject(state, t) ? { ...t, hiddenFields: withHidden(t.hiddenFields, f, h) } : t)) })),
        fail: (err) => toast.error(`Couldn’t change whether ${FIELD_LABELS[field]} is hidden: ${err.message}`),
      });
    },

    startTimer(id) {
      return optimistic((s) => ({ tasks: patchTask(s.tasks, id, { timerStartedAt: new Date().toISOString() }) }), () => api.startTimer(id), reconcileTask);
    },
    stopTimer(id) {
      return optimistic(null, () => api.stopTimer(id), reconcileTask);
    },

    // ---------- subtasks ----------

    addSubtask(taskId, title) {
      const tempId = `tmp-${Date.now()}`;
      return optimistic(
        (s) => ({
          tasks: s.tasks.map((t) => (t.id === taskId ? { ...t, subtasks: [...t.subtasks, { id: tempId, taskId, title, done: false, position: Infinity }] } : t)),
        }),
        () => api.addSubtask(taskId, title),
        (s, sub) => ({ tasks: s.tasks.map((t) => (t.id === taskId ? { ...t, subtasks: t.subtasks.map((x) => (x.id === tempId ? sub : x)) } : t)) })
      );
    },

    updateSubtask(taskId, id, patch) {
      if (typeof id === 'string') return; // still being created
      return optimistic(
        (s) => ({ tasks: s.tasks.map((t) => (t.id === taskId ? { ...t, subtasks: t.subtasks.map((x) => (x.id === id ? { ...x, ...patch } : x)) } : t)) }),
        () => api.updateSubtask(id, patch)
      );
    },

    /** Drag a subtask to `index` in its task's list. */
    reorderSubtask(taskId, id, index) {
      if (typeof id === 'string') return;
      return optimistic(
        (s) => ({
          tasks: s.tasks.map((t) => {
            if (t.id !== taskId) return t;
            const subtasks = t.subtasks.filter((x) => x.id !== id);
            subtasks.splice(index, 0, t.subtasks.find((x) => x.id === id));
            return { ...t, subtasks };
          }),
        }),
        () => api.updateSubtask(id, { index })
      );
    },

    deleteSubtask(taskId, id) {
      if (typeof id === 'string') return;
      return optimistic(
        (s) => ({ tasks: s.tasks.map((t) => (t.id === taskId ? { ...t, subtasks: t.subtasks.filter((x) => x.id !== id) } : t)) }),
        () => api.deleteSubtask(id)
      );
    },

    // ---------- columns ----------

    createColumn(data) {
      return optimistic(null, () => api.createColumn({ ...data, projectId: get().projectId }), (s, col) => ({ columns: [...s.columns, col] }));
    },

    updateColumn(id, patch) {
      return optimistic(
        (s) => ({ columns: s.columns.map((c) => (c.id === id ? { ...c, ...patch } : c)) }),
        () => api.updateColumn(id, patch),
        (s, col) => ({ columns: s.columns.map((c) => (c.id === id ? col : c)) })
      );
    },

    /** Drag-and-drop reorder: put `id` where `overId` is (hidden columns keep their slots). */
    reorderColumn(id, overId) {
      const cols = get().columns;
      const from = cols.findIndex((c) => c.id === id);
      const to = cols.findIndex((c) => c.id === overId);
      if (from < 0 || to < 0 || from === to) return;
      const reordered = [...cols];
      reordered.splice(to, 0, reordered.splice(from, 1)[0]);
      return optimistic(
        () => ({ columns: reordered }),
        () => api.moveColumn(id, to),
        (s, columns) => ({ columns })
      );
    },

    /** dir: -1 left / +1 right, skipping hidden columns */
    shiftColumn(id, dir) {
      const cols = get().columns;
      const visible = cols.filter((c) => !c.hidden);
      const vi = visible.findIndex((c) => c.id === id);
      const neighbour = visible[vi + dir];
      if (!neighbour) return;
      const reordered = cols.filter((c) => c.id !== id);
      const insertAt = dir > 0 ? reordered.findIndex((c) => c.id === neighbour.id) + 1 : reordered.findIndex((c) => c.id === neighbour.id);
      reordered.splice(insertAt, 0, cols.find((c) => c.id === id));
      return optimistic(
        () => ({ columns: reordered }),
        () => api.moveColumn(id, insertAt),
        (s, columns) => ({ columns })
      );
    },

    async deleteColumn(id, moveTo) {
      await optimistic(
        (s) => ({
          columns: s.columns.filter((c) => c.id !== id),
          tasks: moveTo ? s.tasks.map((t) => (t.columnId === id ? { ...t, columnId: moveTo, position: t.position + 1e9 } : t)) : s.tasks,
        }),
        () => api.deleteColumn(id, moveTo)
      );
      get().load();
    },
  };
});

export function tasksForColumn(tasks, columnId) {
  return tasks.filter((t) => t.columnId === columnId).sort(sortByPos);
}
