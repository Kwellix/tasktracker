// The List view on /p/all: every active project's non-archived tasks, grouped by project.
import { useMemo } from 'react';
import { tasksForColumn, useBoard } from '../store';
import { ALL_TASK_ENTRY_STATE, allTaskPath, navigate, projectPath } from '../router';
import { dueMatches, matches, tagMatches } from './Board';
import { DueChip } from './Due';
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
      className="flex w-full items-center gap-3 px-4 py-3 text-left transition-colors hover:bg-hover focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent"
    >
      <PriorityIcon priority={task.priority} />
      <span className={cx('min-w-0 flex-1 truncate text-[14px]', column.isDone ? 'text-muted line-through decoration-faint' : 'text-fg')}>{task.title}</span>
      <span className="hidden max-w-[140px] shrink-0 items-center gap-1 rounded-md bg-hover px-1.5 py-0.5 text-[10.5px] font-medium text-muted sm:inline-flex">
        {project.icon && <span className="leading-none">{project.icon}</span>}
        <span className="truncate">{project.name}</span>
      </span>
      <span className="hidden shrink-0 items-center gap-1.5 text-[12px] text-muted md:inline-flex" data-color={column.color} title={column.name}>
        <ColorDot color={column.color} />
        <span className="truncate">{column.name}</span>
      </span>
      <DueChip dueAt={task.dueAt} hasTime={task.dueHasTime} done={column.isDone} />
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

  const groups = useMemo(() => {
    return projects
      .filter((p) => !p.archived)
      .map((project) => {
        const projectColumns = columns.filter((c) => c.projectId === project.id && !c.hidden);
        const byColumn = [];
        for (const column of projectColumns) {
          const rows = tasksForColumn(tasks, column.id).filter(
            (t) => matches(t, column, query) && dueMatches(t, dueFilter, column.isDone) && tagMatches(t, tagFilter)
          );
          for (const task of rows) byColumn.push({ task, column });
        }
        return { project, rows: byColumn };
      })
      .filter((g) => g.rows.length > 0);
  }, [projects, columns, tasks, query, dueFilter, tagFilter]);

  const total = groups.reduce((n, g) => n + g.rows.length, 0);
  const open = (id) => navigate(allTaskPath(id), { state: ALL_TASK_ENTRY_STATE });

  return (
    <div className="h-full overflow-y-auto px-6 pb-10 pt-1">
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
        {groups.map(({ project, rows }) => (
          <section key={project.id} aria-label={project.name} className="mt-6 first:mt-2">
            <button
              type="button"
              onClick={() => navigate(projectPath(project.id))}
              className="mb-2 flex max-w-full items-center gap-2 rounded-lg text-[15px] font-medium text-fg hover:text-accent"
            >
              {project.icon && <span className="text-[16px] leading-none">{project.icon}</span>}
              <span className="truncate">{project.name}</span>
              <span className="text-[12px] font-normal tabular-nums text-faint">{rows.length}</span>
            </button>
            <ul className="overflow-hidden rounded-2xl border border-line bg-card shadow-card">
              {rows.map(({ task, column }, i) => (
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
