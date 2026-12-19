import { memo } from 'react';
import { useSortable } from '@dnd-kit/sortable';
import { CSS } from '@dnd-kit/utilities';
import { Archive, Check, GripVertical, ListChecks, Repeat, StickyNote, Timer, AlignLeft } from 'lucide-react';
import { useBoard } from '../store';
import { DueChip } from './Due';
import { ProjectIcon } from './ProjectIcon';
import { TagList } from './Tags';
import { ClaimChip } from './Claim';
import { EstimateChip } from './Estimate';
import { cx, Tip } from './ui';
import { REPEATS } from '../../../shared/repeat.js';

export const PRIORITY = {
  none: { label: 'No priority', cls: '' },
  low: { label: 'Low', cls: 'text-faint', bars: 1 },
  medium: { label: 'Medium', cls: 'text-accent', bars: 2 },
  high: { label: 'High', cls: 'text-warn', bars: 3 },
  urgent: { label: 'Urgent', cls: 'text-danger', bars: 3 },
};

export function PriorityIcon({ priority, className }) {
  const p = PRIORITY[priority];
  if (!p?.bars) return null;
  if (priority === 'urgent')
    return (
      <span className={cx('inline-flex size-3.5 items-center justify-center rounded-[3px] bg-danger text-[10px] font-bold leading-none text-card', className)}>!</span>
    );
  return (
    <svg viewBox="0 0 14 14" className={cx('size-3.5', p.cls, className)} aria-label={p.label}>
      {[0, 1, 2].map((i) => (
        <rect key={i} x={1.5 + i * 4.2} y={9 - i * 3} width="3" height={3.5 + i * 3} rx="1" fill="currentColor" opacity={i < p.bars ? 1 : 0.22} />
      ))}
    </svg>
  );
}

function CardBody({ task, isDone, overlay, showProject }) {
  const archiveTask = useBoard((s) => s.archiveTask);
  const completeTask = useBoard((s) => s.completeTask);
  const tagFilter = useBoard((s) => s.tagFilter);
  const project = useBoard((s) => {
    if (!showProject) return null;
    const pid = task.projectId ?? s.columns.find((c) => c.id === task.columnId)?.projectId;
    return s.projects.find((p) => p.id === pid) ?? null;
  });
  const total = task.subtasks.length;
  const done = task.subtasks.filter((s) => s.done).length;
  const hasMeta = task.dueAt || total > 0 || task.note || task.description || task.timerStartedAt || task.estimateMinutes || task.repeat;

  return (
    <div
      className={cx(
        'group/card relative rounded-[var(--radius)] border border-line bg-card py-2.5 pl-4 pr-3 shadow-card transition-[border-color,box-shadow,transform] duration-150',
        !overlay && 'hover:-translate-y-px hover:border-line-strong hover:shadow-lift/40',
        overlay && 'rotate-[1.5deg] cursor-grabbing border-line-strong shadow-lift'
      )}
    >
      {/* drag affordance: appears on hover, the whole card is the handle */}
      <GripVertical aria-hidden className={cx('absolute left-0.5 top-3 size-3.5 text-faint transition-opacity', overlay ? 'opacity-70' : 'opacity-0 group-hover/card:opacity-70')} />
      <div className="flex items-start gap-2">
        <Tip label={isDone ? 'Completed' : 'Mark complete'}>
          <button
            type="button"
            aria-label="Mark complete"
            onPointerDown={(e) => e.stopPropagation()}
            onClick={(e) => {
              e.stopPropagation();
              if (!isDone) completeTask(task.id);
            }}
            className={cx(
              'mt-[1px] flex size-4 shrink-0 items-center justify-center rounded-full border transition-colors',
              isDone ? 'border-ok bg-ok text-card' : 'border-line-strong text-transparent hover:border-ok hover:text-ok'
            )}
          >
            <Check className="size-2.5" strokeWidth={3.5} />
          </button>
        </Tip>
        <PriorityIcon priority={task.priority} className="mt-[2px] shrink-0" />
        <p className={cx('min-w-0 flex-1 text-[13.5px] leading-snug [overflow-wrap:anywhere]', isDone ? 'text-muted line-through decoration-faint' : 'text-fg')}>{task.title}</p>
        {showProject && project && (
          <span className="inline-flex max-w-[140px] shrink-0 items-center gap-1 rounded-md bg-hover px-1.5 py-0.5 text-[10.5px] font-medium text-muted">
            <ProjectIcon project={project} className="text-[10.5px]" imageClassName="size-[14px] rounded-[3px]" />
            <span className="truncate">{project.name}</span>
          </span>
        )}
      </div>

      {task.claim && (
        <div className="mt-1.5 pl-6">
          <ClaimChip claim={task.claim} />
        </div>
      )}

      {task.tags?.length > 0 && (
        <div className="mt-1.5 pl-6">
          <TagList tags={task.tags} max={3} activeNames={tagFilter} onPick={overlay ? undefined : (name) => useBoard.getState().toggleTagFilter(name)} />
        </div>
      )}

      <div className="mt-1.5 flex items-end gap-2 pl-6">
        <div className="min-w-0 flex-1">
          {hasMeta && (
            <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-[11px] text-muted">
              <DueChip dueAt={task.dueAt} hasTime={task.dueHasTime} done={isDone} />
              <EstimateChip task={task} done={isDone} />
              {task.repeat && (
                <span className="inline-flex items-center gap-1" title={REPEATS[task.repeat]?.label}>
                  <Repeat className="size-3.5" /> {REPEATS[task.repeat]?.short}
                </span>
              )}
              {total > 0 && (
                <span className={cx('inline-flex items-center gap-1 tabular-nums', done === total && 'text-ok')}>
                  <ListChecks className="size-3.5" />
                  {done}/{total}
                </span>
              )}
              {task.description && <AlignLeft className="size-3.5 text-faint" aria-label="Has description" />}
              {task.note && <StickyNote className="size-3.5 text-faint" aria-label="Has note" />}
              {task.timerStartedAt && (
                <span className="inline-flex items-center gap-1 text-accent">
                  <Timer className="pulse size-3.5" /> tracking
                </span>
              )}
            </div>
          )}

          {total > 0 && (
            <div className={cx('h-[3px] overflow-hidden rounded-full bg-hover', hasMeta && 'mt-2')}>
              <div className="h-full rounded-full bg-ok transition-[width] duration-300" style={{ width: `${(done / total) * 100}%` }} />
            </div>
          )}
        </div>
        <button
          type="button"
          aria-label="Archive task"
          title="Archive"
          onPointerDown={(e) => e.stopPropagation()}
          onClick={(e) => {
            e.stopPropagation();
            archiveTask(task.id);
          }}
          className="shrink-0 rounded-md p-1 text-faint opacity-0 transition-opacity hover:bg-hover hover:text-fg focus-visible:opacity-100 group-hover/card:opacity-100"
        >
          <Archive className="size-3.5" />
        </button>
      </div>
    </div>
  );
}

export const TaskCard = memo(function TaskCard({ task, isDone, onOpen, showProject }) {
  const select = useBoard((s) => s.select);
  const open = () => (onOpen ? onOpen(task.id) : select(task.id));
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id: task.id, data: { type: 'task' } });

  return (
    <div
      ref={setNodeRef}
      style={{ transform: CSS.Translate.toString(transform), transition }}
      {...attributes}
      {...listeners}
      onClick={open}
      onKeyDown={(e) => {
        if (e.key === 'Enter') open();
        else listeners?.onKeyDown?.(e);
      }}
      title="Click to open · drag to move"
      className={cx('anim-card cursor-grab rounded-[var(--radius)] outline-none focus-visible:ring-2 focus-visible:ring-accent active:cursor-grabbing', isDragging && 'opacity-35')}
    >
      <CardBody task={task} isDone={isDone} showProject={showProject} />
    </div>
  );
});

export function TaskCardOverlay({ task, isDone, showProject }) {
  return (
    <div className={cx('cursor-grabbing', showProject ? 'w-[calc(100vw-64px)] md:w-[500px]' : 'w-[284px]')}>
      <CardBody task={task} isDone={isDone} overlay showProject={showProject} />
    </div>
  );
}
