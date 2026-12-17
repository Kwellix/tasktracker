// The List tab: a compact list of the open project's tasks, or all projects' open tasks when `allProjects`.
import { useMemo } from 'react';
import { tasksForColumn, useBoard } from '../store';
import { AllProjectsList } from './AllProjectsList';
import { dueMatches, matches, tagMatches } from './Board';
import { DueChip } from './Due';
import { PriorityIcon } from './TaskCard';
import { ColorDot, cx } from './ui';

export function BoardList({ allProjects = false }) {
  return allProjects ? <AllProjectsList /> : <ProjectBoardList />;
}

function ProjectBoardList() {
  const columns = useBoard((s) => s.columns);
  const tasks = useBoard((s) => s.tasks);
  const query = useBoard((s) => s.query);
  const dueFilter = useBoard((s) => s.dueFilter);
  const tagFilter = useBoard((s) => s.tagFilter);
  const select = useBoard((s) => s.select);

  const visible = useMemo(() => columns.filter((c) => !c.hidden), [columns]);
  const sections = useMemo(
    () =>
      visible
        .map((column) => ({
          column,
          rows: tasksForColumn(tasks, column.id).filter(
            (t) => matches(t, column, query) && dueMatches(t, dueFilter, column.isDone) && tagMatches(t, tagFilter)
          ),
        }))
        .filter((s) => s.rows.length > 0),
    [visible, tasks, query, dueFilter, tagFilter]
  );
  const filtered = !!query || dueFilter !== 'all' || tagFilter.length > 0;
  const total = sections.reduce((n, s) => n + s.rows.length, 0);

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
            No tasks yet. Add one to get started.
          </div>
        )}
        {tasks.length > 0 && total === 0 && (
          <div className="rounded-2xl border border-line bg-card/60 px-5 py-8 text-center text-[14px] text-muted">
            No tasks match these filters.
          </div>
        )}
        {sections.map(({ column, rows }) => (
          <section key={column.id} aria-label={column.name} className="mt-6 first:mt-2">
            <h2 className="mb-2 flex items-center gap-2 text-[12px] font-semibold uppercase tracking-[0.08em] text-faint">
              <ColorDot color={column.color} />
              <span>{column.name}</span>
              <span className="rounded-full bg-hover px-1.5 text-[11px] font-medium normal-case tracking-normal tabular-nums text-muted">{rows.length}</span>
            </h2>
            <ul className="overflow-hidden rounded-2xl border border-line bg-card shadow-card">
              {rows.map((task, i) => (
                <li key={task.id} className={cx(i > 0 && 'border-t border-line')}>
                  <button
                    type="button"
                    onClick={() => select(task.id)}
                    className="flex w-full items-center gap-3 px-4 py-3 text-left transition-colors hover:bg-hover focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent"
                  >
                    <PriorityIcon priority={task.priority} />
                    <span className={cx('min-w-0 flex-1 truncate text-[14px]', column.isDone ? 'text-muted line-through decoration-faint' : 'text-fg')}>{task.title}</span>
                    <DueChip dueAt={task.dueAt} hasTime={task.dueHasTime} done={column.isDone} />
                  </button>
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
    </div>
  );
}
