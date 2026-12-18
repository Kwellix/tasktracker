import { useMemo, useState } from 'react';
import { closestCenter, closestCorners, DndContext, DragOverlay, KeyboardSensor, PointerSensor, pointerWithin, useSensor, useSensors } from '@dnd-kit/core';
import { arrayMove, horizontalListSortingStrategy, SortableContext, sortableKeyboardCoordinates } from '@dnd-kit/sortable';
import { dueInfo } from '../../../shared/due.js';
import { groupAllColumns } from '../allProjects';
import { tasksForColumn, useBoard } from '../store';
import { ALL_TASK_ENTRY_STATE, allTaskPath, navigate } from '../router';
import { AddColumn, Column, ColumnOverlay } from './Column';
import { TaskCardOverlay } from './TaskCard';
import { RemoveColumnDialog } from './RemoveColumnDialog';

const colKey = (id) => `col-${id}`;

const PRIORITY_WORDS = { low: 'low priority', medium: 'medium priority', high: 'high priority', urgent: 'urgent priority' };

/** Every piece of information on a task, as one searchable string. */
function searchText(task, column) {
  const due = dueInfo(task.dueAt, task.dueHasTime);
  return [
    `#${task.id}`,
    task.title,
    task.description,
    task.note,
    ...task.subtasks.map((s) => s.title),
    ...(task.tags || []).map((t) => `#${t} ${t}`),
    column?.name,
    PRIORITY_WORDS[task.priority],
    due && `${due.label} ${due.date.toLocaleDateString(undefined, { weekday: 'long', month: 'long', day: 'numeric' })}`,
    task.timerStartedAt && 'tracking timer running',
  ]
    .filter(Boolean)
    .join('\n')
    .toLowerCase();
}

/** All words must appear somewhere on the task, in any field and any order. */
export function matches(task, column, query) {
  if (!query.trim()) return true;
  const text = searchText(task, column);
  return query
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((word) => text.includes(word));
}

/** With tags selected, a task shows if it has any of them. */
export function tagMatches(task, selected) {
  if (!selected.length) return true;
  return (task.tags || []).some((t) => selected.includes(t.toLowerCase()));
}

export function dueMatches(task, filter, isDoneCol) {
  if (filter === 'all') return true;
  if (isDoneCol) return false;
  const info = dueInfo(task.dueAt, task.dueHasTime);
  if (!info) return false;
  return filter === 'overdue' ? info.tone === 'overdue' : info.days <= 7;
}

const isColumnSort = (c) => c.data?.current?.type === 'column-sort';

/**
 * Columns being reordered snap to the nearest column. Cards prefer the card under the pointer,
 * then the column body, then the nearest corners.
 */
function collision(args) {
  if (args.active.data.current?.type === 'column-sort') {
    return closestCenter({ ...args, droppableContainers: args.droppableContainers.filter(isColumnSort) });
  }
  args = { ...args, droppableContainers: args.droppableContainers.filter((c) => !isColumnSort(c)) };
  const hits = pointerWithin(args);
  const cards = hits.filter((h) => typeof h.id === 'number');
  if (cards.length) return closestCenter({ ...args, droppableContainers: args.droppableContainers.filter((c) => cards.some((h) => h.id === c.id)) });
  if (hits.length) return hits;
  return closestCorners(args);
}

export function Board() {
  const columns = useBoard((s) => s.columns);
  const projects = useBoard((s) => s.projects);
  const tasks = useBoard((s) => s.tasks);
  const query = useBoard((s) => s.query);
  const dueFilter = useBoard((s) => s.dueFilter);
  const tagFilter = useBoard((s) => s.tagFilter);
  const allMode = useBoard((s) => s.projectId === 'all');
  const { moveTask, setDragging, reorderColumn } = useBoard.getState();
  const [activeColumnId, setActiveColumnId] = useState(null);
  const openTask = (id) => navigate(allTaskPath(id), { state: ALL_TASK_ENTRY_STATE });

  const visible = useMemo(() => columns.filter((c) => !c.hidden), [columns]);
  // In all-projects mode one Open/In Progress/Done column spans every project with that status.
  const boardColumns = useMemo(() => {
    if (!allMode) return visible.map((c) => ({ id: c.id, name: c.name, color: c.color, isDone: c.isDone, members: [c] }));
    return groupAllColumns(columns, projects).map((g) => ({
      id: `status:${g.key}`,
      name: g.name,
      color: g.color,
      isDone: g.isDone,
      members: g.columns,
    }));
  }, [allMode, columns, projects, visible]);
  const tasksById = useMemo(() => new Map(tasks.map((t) => [t.id, t])), [tasks]);
  const filtered = !!query || dueFilter !== 'all' || tagFilter.length > 0;

  // column key -> ordered task ids, honouring the active filters (all projects keep their project/column order)
  const { derived, totals, groupsByKey } = useMemo(() => {
    const out = {};
    const counts = {};
    const byKey = new Map();
    for (const c of boardColumns) {
      const key = colKey(c.id);
      const members = new Map(c.members.map((m, i) => [m.id, i]));
      const columnTasks = tasks
        .filter((t) => members.has(t.columnId))
        .sort((a, b) => members.get(a.columnId) - members.get(b.columnId) || a.position - b.position || a.id - b.id);
      byKey.set(key, c);
      counts[key] = columnTasks.length;
      out[key] = columnTasks
        .filter((t) => matches(t, c, query) && dueMatches(t, dueFilter, c.isDone) && tagMatches(t, tagFilter))
        .map((t) => t.id);
    }
    return { derived: out, totals: counts, groupsByKey: byKey };
  }, [boardColumns, tasks, query, dueFilter, tagFilter]);

  // while dragging we work on a local copy so cards can hop between columns smoothly
  const [dragItems, setDragItems] = useState(null);
  const [activeId, setActiveId] = useState(null);
  const [removing, setRemoving] = useState(null);
  const items = dragItems || derived;

  const sensors = useSensors(useSensor(PointerSensor, { activationConstraint: { distance: 6 } }), useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }));

  const findContainer = (id) => (id in items ? id : Object.keys(items).find((k) => items[k].includes(id)));

  function onDragStart({ active }) {
    if (active.data.current?.type === 'column-sort') return setActiveColumnId(active.data.current.columnId);
    setDragging(true);
    setActiveId(active.id);
    setDragItems(derived);
  }

  function onDragOver({ active, over }) {
    if (!over || active.data.current?.type === 'column-sort') return;
    const from = findContainer(active.id);
    const to = findContainer(over.id);
    if (!from || !to || from === to) return;
    setDragItems((prev) => {
      const src = prev[from].filter((id) => id !== active.id);
      const dst = [...prev[to]];
      const overIndex = dst.indexOf(over.id);
      const below = over.rect && active.rect.current.translated && active.rect.current.translated.top > over.rect.top + over.rect.height / 2;
      const index = overIndex >= 0 ? overIndex + (below ? 1 : 0) : dst.length;
      dst.splice(index, 0, active.id);
      return { ...prev, [from]: src, [to]: dst };
    });
  }

  function finish() {
    setActiveColumnId(null);
    setDragItems(null);
    setActiveId(null);
    setDragging(false);
  }

  function onDragEnd({ active, over }) {
    if (active.data.current?.type === 'column-sort') {
      const overId = over?.data.current?.columnId;
      finish();
      if (overId != null && overId !== active.data.current.columnId) reorderColumn(active.data.current.columnId, overId);
      return;
    }
    const container = over && findContainer(over.id);
    if (!container) return finish();
    let list = items[container];
    const oldIndex = list.indexOf(active.id);
    const overIndex = list.indexOf(over.id);
    if (overIndex >= 0 && oldIndex !== overIndex) list = arrayMove(list, oldIndex, overIndex);

    const task = tasksById.get(active.id);
    const target = groupsByKey.get(container);
    if (!task || !target) return finish();
    // In all-projects mode resolve the merged status back to the task's own project column.
    const projectId = task.projectId ?? columns.find((c) => c.id === task.columnId)?.projectId;
    const targetColumn = allMode ? target.members.find((c) => c.projectId === projectId) : target.members[0];
    if (!targetColumn) return finish();
    const columnId = targetColumn.id;

    // translate the (possibly filtered/merged) visual index into an index among this column's tasks
    const all = tasksForColumn(tasks, columnId).filter((t) => t.id !== active.id);
    const columnIds = new Set(all.map((t) => t.id));
    const pos = list.indexOf(active.id);
    const nextId = list.slice(pos + 1).find((id) => columnIds.has(id));
    const prevId = list.slice(0, pos).reverse().find((id) => columnIds.has(id));
    const index = nextId != null ? all.findIndex((t) => t.id === nextId) : prevId != null ? all.findIndex((t) => t.id === prevId) + 1 : 0;

    const currentIndex = tasksForColumn(tasks, task.columnId).findIndex((t) => t.id === task.id);
    finish();
    if (task.columnId !== columnId || currentIndex !== index) moveTask(active.id, columnId, index);
  }

  const activeTask = activeId != null ? tasksById.get(activeId) : null;

  return (
    <>
      <DndContext sensors={sensors} collisionDetection={collision} onDragStart={onDragStart} onDragOver={onDragOver} onDragEnd={onDragEnd} onDragCancel={finish}>
        <div className="flex h-full items-start gap-3 overflow-x-auto px-6 pb-6 pt-1">
          <SortableContext items={boardColumns.map((c) => `colsort-${c.id}`)} strategy={horizontalListSortingStrategy}>
          {boardColumns.map((c, i) => (
            <Column
              key={c.id}
              column={c}
              taskIds={items[colKey(c.id)] || []}
              tasksById={tasksById}
              totalCount={totals[colKey(c.id)] ?? 0}
              filtered={filtered}
              isFirst={i === 0}
              isLast={i === boardColumns.length - 1}
              onRemove={() => setRemoving(c)}
              allMode={allMode}
              showProject={allMode}
              onOpenTask={allMode ? openTask : undefined}
            />
          ))}
          </SortableContext>
          {!allMode && <AddColumn />}
        </div>
        <DragOverlay dropAnimation={{ duration: 180, easing: 'cubic-bezier(0.2, 0.9, 0.3, 1)' }}>
          {activeColumnId != null && (
            <ColumnOverlay column={columns.find((c) => c.id === activeColumnId)} tasks={tasksForColumn(tasks, activeColumnId)} />
          )}
          {activeTask && <TaskCardOverlay task={activeTask} isDone={columns.find((c) => c.id === activeTask.columnId)?.isDone} showProject={allMode} />}
        </DragOverlay>
      </DndContext>
      <RemoveColumnDialog column={removing} onClose={() => setRemoving(null)} />
    </>
  );
}
