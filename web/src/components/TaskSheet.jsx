// The board's task sheet: adapts the board store to the shared TaskDetailSheet.
import { useEffect, useMemo, useRef } from 'react';
import { useBoard } from '../store';
import { useOfflineState } from '../offline';
import { TaskDetailSheet } from './TaskDetail';

export function TaskSheet() {
  const selectedId = useBoard((s) => s.selectedId);
  const task = useBoard((s) => s.tasks.find((t) => t.id === s.selectedId));
  const project = useBoard((s) => s.project);
  const columns = useBoard((s) => s.columns);
  const projects = useBoard((s) => s.projects);
  const loaded = useBoard((s) => s.loaded);
  const readOnly = useOfflineState().offline;

  // keep showing the last task while the sheet animates closed
  const last = useRef(task);
  if (task) last.current = task;
  const shown = task || last.current;

  // the task disappeared (archived/deleted elsewhere): close; wait for the board to load first
  useEffect(() => {
    if (loaded && selectedId != null && !task) useBoard.getState().select(null);
  }, [loaded, selectedId, task]);

  const id = shown?.id;
  const caps = useMemo(() => {
    if (id == null) return null;
    const s = () => useBoard.getState();
    return {
      updateTask: (patch) => s().updateTask(id, patch),
      moveToColumn: (columnId) => s().moveTask(id, columnId, 0),
      startTimer: () => s().startTimer(id),
      stopTimer: () => s().stopTimer(id),
      addSubtask: (title) => s().addSubtask(id, title),
      updateSubtask: (sid, patch) => s().updateSubtask(id, sid, patch),
      reorderSubtask: (sid, index) => s().reorderSubtask(id, sid, index),
      deleteSubtask: (sid) => s().deleteSubtask(id, sid),
      archive: () => s().archiveTask(id),
      remove: () => s().deleteTask(id),
      moveToProject: (projectId) => s().moveTaskToProject(id, projectId),
      setFieldHidden: (field, hidden) => s().setFieldHidden(id, field, hidden),
      refreshProjects: () => s().loadHome(),
      refreshTags: () => s().refreshTags(),
      refreshTask: () => s().load(),
    };
  }, [id]);

  const view = shown && project ? { kind: 'task', task: shown, project, columns } : null;

  return <TaskDetailSheet open={selectedId != null && !!task} onClose={() => useBoard.getState().select(null)} view={view} caps={caps} projects={projects} readOnly={readOnly} />;
}
