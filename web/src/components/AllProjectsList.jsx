// The List view on /p/all: every active project's tasks grouped by status (column name), like a project list.
import { useMemo } from 'react';
import { tasksForColumn, useBoard } from '../store';
import { ALL_TASK_ENTRY_STATE, allTaskPath, navigate } from '../router';
import { dueMatches, matches, tagMatches } from './Board';
import { DueChip } from './Due';
import { ProjectIcon } from './ProjectIcon';
import { PriorityIcon } from './TaskCard';
import { ColorDot, cx } from './ui';

function TaskRow({ task, column, project, onOpen }) {
  return (
    <a
      href={allTaskPath(task.id)}
      onClick={(e) => {
        if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
        e.preventDefault();
        onOpen(task.id);
      }}
      className="flex w-full items-center gap-2 px-3 py-2.5 text-left transition-colors hover:bg-hover focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent sm:gap-3 sm:px-4 sm:py-3"
    >
      <PriorityIcon priority={task.priority} />
      <span className={cx('min-w-0 flex-1 truncate text-[13.5px] sm:text-[14px]', column.isDone ? 'text-muted line-through decoration-faint' : 'text-fg')}>{task.title}</span>
      <span className="inline-flex max-w-[92px] shrink-0 items-center gap-1 rounded-md bg-hover px-1.5 py-0.5 text-[10.5px] font-medium text-muted sm:max-w-[140px]">
        <ProjectIcon project={project} className="text-[10.5px]" imageClassName="size-[14px] rounded-[3px]" />
        <span className="truncate">{project.name}</span>
      </span>
      <span className="hidden shrink-0 sm:inline-flex">
        <DueChip dueAt={task.dueAt} hasTime={task.dueHasTime} done={column.isDone} />
      </span>
      <span className="shrink-0 sm:hidden">
        <DueChip dueAt={task.dueAt} hasTime={task.dueHasTime} done={column.isDone} compact />
      </span>
    </a>
  );
}

export function AllProjectsList() {
  const columns = useBoard((s) => s.columns);
  const tasks = useBoard((s) => s.tasks);
  const projects = useBoard((s) => s.projects);
  const query = useBoard((s) => s.query);
  const dueFilter = useBoard((s) => s.dueFilter);
  const tagFilter = useBoard((s) => s.tagFilter);
  const filtered = !!query || dueFilter !== 'all' || tagFilter.length > 0;

  // Group by status name across projects (saved project order, then column order). A project's
  // Open merges with another project's Open; a status unique to one project still gets its own section.
  const groups = useMemo(() => {
    const active = projects.filter((p) => !p.archived);
    const order = new Map(active.map((p, i) => [p.id, i]));
    const activeCols = columns
      .filter((c) => order.has(c.projectId) && !c.hidden)
      .sort((a, b) => order.get(a.projectId) - order.get(b.projectId) || a.position - b.position);
    const byStatus = new Map();
    for (const column of activeCols) {
      const project = active.find((p) => p.id === column.projectId);
      if (!project) continue;
      const rows = tasksForColumn(tasks, column.id).filter(
        (t) => matches(t, column, query) && dueMatches(t, dueFilter, column.isDone) && tagMatches(t, tagFilter)
      );
      if (!rows.length) continue;
      const key = column.name.trim().toLowerCase();
      let group = byStatus.get(key);
      if (!group) {
        group = { key, name: column.name, color: column.color, rows: [] };
        byStatus.set(key, group);
      }
      for (const task of rows) group.rows.push({ task, column, project });
    }
    return [...byStatus.values()];
  }, [projects, columns, tasks, query, dueFilter, tagFilter]);

  const total = groups.reduce((n, g) => n + g.rows.length, 0);
  const open = (id) => navigate(allTaskPath(id), { state: ALL_TASK_ENTRY_STATE });

  return (
    <div className="h-full overflow-y-auto px-4 pb-10 pt-1 sm:px-6">
      <div className="mx-auto max-w-[900px]">
        {filtered && tasks.length > 0 && (
          <p className="mb-3 text-[12.5px] text-muted">
            Showing {total} of {tasks.length} tasks
          </p>
        )}
        {tasks.length === 0 && (
          <div className="rounded-2xl border border-line bg-card/60 px-5 py-8 text-center text-[14px] text-muted">
            No tasks yet. Open a project to add one.
          </div>
        )}
        {tasks.length > 0 && total === 0 && (
          <div className="rounded-2xl border border-line bg-card/60 px-5 py-8 text-center text-[14px] text-muted">
            No tasks match these filters.
          </div>
        )}
        {groups.map((group) => (
          <section key={group.key} aria-label={group.name} className="mt-6 first:mt-2">
            <h2 className="mb-2 flex items-center gap-2 text-[12px] font-semibold uppercase tracking-[0.08em] text-faint">
              <ColorDot color={group.color} />
              <span>{group.name}</span>
              <span className="rounded-full bg-hover px-1.5 text-[11px] font-medium normal-case tracking-normal tabular-nums text-muted">{group.rows.length}</span>
            </h2>
            <ul className="overflow-hidden rounded-2xl border border-line bg-card shadow-card">
              {group.rows.map(({ task, column, project }, i) => (
                <li key={task.id} className={cx(i > 0 && 'border-t border-line')}>
                  <TaskRow task={task} column={column} project={project} onOpen={open} />
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
    </div>
  );
}
