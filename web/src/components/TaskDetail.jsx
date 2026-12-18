// The task details panel, shared by every entry point. It knows nothing about stores or routes: the board and the
// all-projects screen each adapt their data and mutations to the `caps` interface below.
//
// caps (all return promises; failures reject after the adapter has shown its own error):
//   updateTask(patch), moveToColumn(columnId), startTimer(), stopTimer(),
//   addSubtask(title), updateSubtask(id, patch), reorderSubtask(id, index), deleteSubtask(id),
//   archive(), remove(), moveToProject(projectId), setFieldHidden(field, hidden),
//   refreshProjects(), refreshTags(), refreshTask()
import { createContext, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { toast } from 'sonner';
import { closestCenter, DndContext, KeyboardSensor, PointerSensor, useSensor, useSensors } from '@dnd-kit/core';
import { SortableContext, sortableKeyboardCoordinates, useSortable, verticalListSortingStrategy } from '@dnd-kit/sortable';
import { CSS } from '@dnd-kit/utilities';
import { AlertCircle, Archive, Check, ChevronDown, EyeOff, FolderInput, GripVertical, MoreHorizontal, Pause, Play, Plus, Repeat, Trash2, X } from 'lucide-react';
import { formatDuration } from '../../../shared/due.js';
import { nextDates, REPEATS } from '../../../shared/repeat.js';
import { createFieldSync, FieldSyncContext, useFlushRegistration } from '../fieldSync';
import { FIELD_LABELS, hiddenKeys } from '../fieldVisibility';
import { DuePicker, dueDay, StartPicker } from './Due';
import { TagEditor } from './Tags';
import { ClaimBanner } from './Claim';
import { EstimatePicker } from './Estimate';
import { NoteField } from './Note';
import { PRIORITY, PriorityIcon } from './TaskCard';
import { ProjectIcon } from './ProjectIcon';
import { Button, ColorDot, cx, IconButton, Menu, MenuContent, MenuItem, MenuSeparator, MenuSub, MenuSubContent, MenuSubTrigger, MenuTrigger, Popover, PopoverContent, PopoverTrigger, Sheet, useNow } from './ui';

const DetailContext = createContext(null);
const useDetail = () => useContext(DetailContext);

/** Textarea that grows with its content and autosaves (debounced + on blur). `field` lets Hide flush a pending edit. */
function AutoField({ value, onSave, field, className, placeholder, singleLine, autoFocus, minRows = 1 }) {
  const [local, setLocal] = useState(value);
  const focused = useRef(false);
  const timer = useRef();
  const ref = useRef(null);

  useEffect(() => {
    if (!focused.current) setLocal(value);
  }, [value]);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${el.scrollHeight}px`;
  }, [local]);

  const flush = (v = local) => {
    clearTimeout(timer.current);
    if (v !== value && !(singleLine && !v.trim())) onSave(v);
  };
  useFlushRegistration(field, () => flush());

  return (
    <textarea
      ref={ref}
      rows={minRows}
      value={local}
      autoFocus={autoFocus}
      placeholder={placeholder}
      onFocus={() => (focused.current = true)}
      onBlur={() => {
        focused.current = false;
        flush();
        if (singleLine && !local.trim()) setLocal(value);
      }}
      onChange={(e) => {
        const v = singleLine ? e.target.value.replace(/\n/g, ' ') : e.target.value;
        setLocal(v);
        clearTimeout(timer.current);
        timer.current = setTimeout(() => flush(v), 600);
      }}
      onKeyDown={(e) => {
        if (singleLine && e.key === 'Enter') {
          e.preventDefault();
          e.currentTarget.blur();
        }
      }}
      className={cx('block w-full overflow-hidden bg-transparent outline-none placeholder:text-faint', className)}
    />
  );
}

/** "Hide <field>" button of a row or section. */
function HideButton({ field, className }) {
  const { hide, pendingField, readOnly } = useDetail();
  const label = FIELD_LABELS[field];
  const busy = pendingField(field);
  return (
    <button
      type="button"
      aria-label={`Hide ${label}`}
      title={`Hide ${label}`}
      disabled={readOnly || busy}
      aria-busy={busy || undefined}
      onClick={() => hide(field, true)}
      className={cx(
        'inline-flex size-6 shrink-0 items-center justify-center rounded-md text-faint outline-none transition-opacity hover:bg-hover hover:text-fg focus-visible:opacity-100 focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-40',
        // always reachable on touch screens; revealed on hover / focus with a pointer
        'opacity-0 group-hover/field:opacity-100 [@media(hover:none)]:opacity-100',
        busy && 'opacity-100',
        className
      )}
    >
      <EyeOff className="size-3.5" />
    </button>
  );
}

/** A property row. A hidden field renders nothing; the Hidden menu brings it back in this same position. */
function Row({ field, label, children }) {
  const { task } = useDetail();
  if (field && task.hiddenFields?.includes(field)) return null;
  return (
    <div data-field={field} className="group/field grid grid-cols-[96px_1fr] items-start gap-3 py-1.5">
      <div className="flex items-start gap-1 pt-1.5 text-[12px] text-faint">
        <span className="min-w-0 truncate">{label}</span>
        {field && <HideButton field={field} className="-mt-1 ml-auto" />}
      </div>
      <div className="min-w-0">{children}</div>
    </div>
  );
}

function Section({ field, title, aside, children }) {
  const { task } = useDetail();
  if (field && task.hiddenFields?.includes(field)) return null;
  return (
    <section data-field={field} className="group/field px-6 py-4">
      <div className="mb-2 flex items-center gap-2">
        <h3 className="text-[11px] font-semibold uppercase tracking-[0.08em] text-faint">{title}</h3>
        {aside}
        {field && <HideButton field={field} className="-my-1 ml-auto" />}
      </div>
      {children}
    </section>
  );
}

function StatusPicker() {
  const { task, columns, caps } = useDetail();
  const current = columns.find((c) => c.id === task.columnId);
  return (
    <Menu>
      <MenuTrigger asChild>
        <button type="button" className="inline-flex h-8 items-center gap-2 rounded-lg border border-line px-2.5 text-[13px] hover:bg-hover">
          <ColorDot color={current?.color} />
          {current?.name}
          {current?.hidden && <span className="text-faint">(hidden)</span>}
          <ChevronDown className="size-3.5 text-faint" />
        </button>
      </MenuTrigger>
      <MenuContent align="start">
        {columns
          .filter((c) => !c.hidden)
          .map((c) => (
            <MenuItem key={c.id} onSelect={() => c.id !== task.columnId && caps.moveToColumn(c.id).catch(() => {})}>
              <ColorDot color={c.color} /> <span className="flex-1">{c.name}</span>
              {c.id === task.columnId && <Check className="!text-accent" />}
            </MenuItem>
          ))}
      </MenuContent>
    </Menu>
  );
}

function PriorityPicker() {
  const { task, save } = useDetail();
  return (
    <div className="inline-flex rounded-lg border border-line p-0.5">
      {Object.entries(PRIORITY).map(([key, p]) => (
        <button
          key={key}
          type="button"
          title={p.label}
          onClick={() => save('priority', { priority: key })}
          className={cx(
            'inline-flex h-7 items-center gap-1.5 rounded-md px-2 text-[12px] transition-colors',
            task.priority === key ? 'bg-accent-soft text-fg shadow-sm' : 'text-muted hover:text-fg'
          )}
        >
          {key === 'none' ? 'None' : <PriorityIcon priority={key} />}
          {key !== 'none' && <span className="hidden sm:inline">{p.label}</span>}
        </button>
      ))}
    </div>
  );
}

/** How often the task comes back. Finishing it adds the next one; the hint says when that will be due. */
function RepeatPicker() {
  const { task, save } = useDetail();
  const next = task.repeat && nextDates(task, task.repeat);
  const nextDay = next && (next.dueAt || next.startAt);
  return (
    <div className="flex flex-wrap items-center gap-2">
      <Menu>
        <MenuTrigger asChild>
          <button type="button" className={cx('inline-flex h-8 items-center gap-2 rounded-lg border border-line px-2.5 text-[13px] hover:bg-hover', !task.repeat && 'text-muted')}>
            <Repeat className="size-3.5 text-faint" />
            {task.repeat ? REPEATS[task.repeat].label : 'Doesn’t repeat'}
            <ChevronDown className="size-3.5 text-faint" />
          </button>
        </MenuTrigger>
        <MenuContent align="start">
          {[['', 'Doesn’t repeat'], ...Object.entries(REPEATS).map(([k, r]) => [k, r.label])].map(([key, label]) => (
            <MenuItem key={key || 'none'} onSelect={() => (task.repeat || '') !== key && save('repeat', { repeat: key || null })}>
              <span className="flex-1">{label}</span>
              {(task.repeat || '') === key && <Check className="!text-accent" />}
            </MenuItem>
          ))}
        </MenuContent>
      </Menu>
      {nextDay && (
        <span className="text-[12px] text-faint">
          Next one {next.dueAt ? 'due' : 'starts'} {new Date(nextDay.length > 10 ? nextDay : `${nextDay}T12:00`).toLocaleDateString(undefined, { weekday: 'short', month: 'short', day: 'numeric' })} when this is done
        </span>
      )}
    </div>
  );
}

function TimeTracker() {
  const { task, caps } = useDetail();
  const running = !!task.timerStartedAt;
  const now = useNow(1000, running);
  const total = task.timeSpent + (running ? Math.max(0, (now - Date.parse(task.timerStartedAt)) / 1000) : 0);
  return (
    <div className="flex items-center gap-2">
      <Button size="sm" variant={running ? 'primary' : 'outline'} onClick={() => (running ? caps.stopTimer() : caps.startTimer()).catch(() => {})}>
        {running ? <Pause className="size-3.5" /> : <Play className="size-3.5" />}
        {running ? 'Pause' : total ? 'Resume' : 'Start timer'}
      </Button>
      <span className={cx('font-mono text-[13px] tabular-nums', running ? 'text-accent' : 'text-muted')}>{total ? formatDuration(total) : '—'}</span>
      {running && <span className="pulse size-1.5 rounded-full bg-accent" />}
    </div>
  );
}

/** One subtask; drag it by the grip (the title stays editable text). */
function SubtaskRow({ sub: s }) {
  const { caps, track } = useDetail();
  const { attributes, listeners, setNodeRef, setActivatorNodeRef, transform, transition, isDragging } = useSortable({ id: s.id, disabled: typeof s.id === 'string' });
  return (
    <li
      ref={setNodeRef}
      style={{ transform: CSS.Translate.toString(transform), transition }}
      className={cx('group/sub relative flex items-start gap-2 rounded-lg px-2 py-1 hover:bg-hover/60', isDragging && 'z-10 bg-card shadow-lift')}
    >
      <button
        type="button"
        ref={setActivatorNodeRef}
        {...attributes}
        {...listeners}
        aria-label={`Drag to reorder “${s.title}”`}
        className="mt-1 shrink-0 cursor-grab touch-none rounded text-faint opacity-0 focus-visible:opacity-100 active:cursor-grabbing group-hover/sub:opacity-100"
      >
        <GripVertical className="size-3.5" />
      </button>
      <button
        type="button"
        aria-label={s.done ? 'Mark not done' : 'Mark done'}
        onClick={() => track('subtasks', caps.updateSubtask(s.id, { done: !s.done }))}
        className={cx(
          'mt-[3px] flex size-4 shrink-0 items-center justify-center rounded-[5px] border transition-colors',
          s.done ? 'border-ok bg-ok text-card' : 'border-line-strong hover:border-ok'
        )}
      >
        {s.done && <Check className="size-3" strokeWidth={3.5} />}
      </button>
      <AutoField
        singleLine
        field="subtasks"
        value={s.title}
        onSave={(title) => track('subtasks', caps.updateSubtask(s.id, { title }))}
        className={cx('text-[13.5px] leading-[22px]', s.done && 'text-muted line-through decoration-faint')}
      />
      <button
        type="button"
        aria-label="Delete subtask"
        onClick={() => track('subtasks', caps.deleteSubtask(s.id))}
        className="mt-0.5 rounded p-0.5 text-faint opacity-0 hover:text-danger group-hover/sub:opacity-100 focus-visible:opacity-100 [@media(hover:none)]:opacity-100"
      >
        <X className="size-3.5" />
      </button>
    </li>
  );
}

function Subtasks() {
  const { task, caps, track } = useDetail();
  const [draft, setDraft] = useState('');
  const done = task.subtasks.filter((s) => s.done).length;
  const total = task.subtasks.length;
  const sensors = useSensors(useSensor(PointerSensor, { activationConstraint: { distance: 4 } }), useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }));
  const onDragEnd = ({ active, over }) => {
    if (over && active.id !== over.id) track('subtasks', caps.reorderSubtask(active.id, task.subtasks.findIndex((s) => s.id === over.id)));
  };
  const add = () => {
    if (!draft.trim()) return;
    track('subtasks', caps.addSubtask(draft.trim()));
    setDraft('');
  };
  // an added-but-not-submitted subtask is saved rather than lost when the section is hidden
  useFlushRegistration('subtasks', add);

  return (
    <Section
      field="subtasks"
      title="Subtasks"
      aside={
        total > 0 && (
          <span className="flex flex-1 items-center gap-2 text-[11px] tabular-nums text-faint">
            {done}/{total}
            <span className="h-1 max-w-[120px] flex-1 overflow-hidden rounded-full bg-hover">
              <span className="block h-full rounded-full bg-ok transition-[width] duration-300" style={{ width: `${(done / total) * 100}%` }} />
            </span>
          </span>
        )
      }
    >
      <DndContext sensors={sensors} collisionDetection={closestCenter} onDragEnd={onDragEnd}>
        <SortableContext items={task.subtasks.map((s) => s.id)} strategy={verticalListSortingStrategy}>
          <ul className="-mx-2">
            {task.subtasks.map((s) => (
              <SubtaskRow key={s.id} sub={s} />
            ))}
          </ul>
        </SortableContext>
      </DndContext>
      <div className="mt-1 flex items-center gap-2 rounded-lg px-0 py-1">
        <Plus className="ml-[22px] size-4 shrink-0 text-faint" />
        <input
          value={draft}
          aria-label="Add a subtask"
          placeholder="Add a subtask…"
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => e.key === 'Enter' && add()}
          className="h-7 flex-1 bg-transparent text-[13.5px] outline-none placeholder:text-faint"
        />
      </div>
    </Section>
  );
}

const fmt = (iso) => (iso ? new Date(iso).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' }) : '');

/** Submenu listing the other active projects; the task keeps its column name when the target has one. */
function MoveToProject() {
  const { task, project, projects, caps } = useDetail();
  const others = projects.filter((p) => !p.archived && p.id !== project.id);
  return (
    <MenuSub>
      <MenuSubTrigger disabled={!others.length}>
        <FolderInput /> Move to project
      </MenuSubTrigger>
      <MenuSubContent className="max-h-[50vh] min-w-[200px] overflow-y-auto">
        {others.map((p) => (
          <MenuItem key={p.id} onSelect={() => caps.moveToProject(p.id).catch(() => {})}>
            <span className="flex w-4 shrink-0 items-center justify-center text-[14px] leading-none">
              <ProjectIcon project={p} imageClassName="size-4 rounded-[4px]" />
            </span>
            <span className="min-w-0 flex-1 truncate">{p.name}</span>
          </MenuItem>
        ))}
      </MenuSubContent>
    </MenuSub>
  );
}

/** The stable "Hidden" entry: lists what is hidden on this task and restores fields one by one. */
function HiddenMenu() {
  const { task, hide, pendingField, readOnly } = useDetail();
  const hidden = hiddenKeys(task);
  const running = !!task.timerStartedAt;
  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button size="sm" variant="ghost" aria-label={`Hidden fields: ${hidden.length}`} title="Fields hidden in this project">
          <EyeOff className="size-3.5" /> Hidden
          {hidden.length > 0 && <span className="rounded-full bg-hover px-1.5 text-[11px] tabular-nums text-muted">{hidden.length}</span>}
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-[min(88vw,280px)]" aria-label="Hidden fields">
        <p className="px-1 pb-2 text-[12px] leading-snug text-faint">Hidden fields keep their values and apply to every task in this project. Restoring puts a field back where it was.</p>
        {hidden.length === 0 ? (
          <p className="px-1 py-1.5 text-[13px] text-muted">Nothing is hidden in this project.</p>
        ) : (
          <ul className="space-y-0.5">
            {hidden.map((field) => (
              <li key={field} className="flex items-center gap-2 rounded-lg px-1 py-1">
                <span className="min-w-0 flex-1 truncate text-[13px] text-fg">
                  {FIELD_LABELS[field]}
                  {field === 'timeSpent' && running && <span className="ml-1.5 text-[11px] text-accent">timer running</span>}
                </span>
                <Button size="sm" variant="outline" aria-label={`Restore ${FIELD_LABELS[field]}`} disabled={readOnly || pendingField(field)} onClick={() => hide(field, false)}>
                  Restore
                </Button>
              </li>
            ))}
          </ul>
        )}
      </PopoverContent>
    </Popover>
  );
}

function TaskBody() {
  const { task, project, caps, save } = useDetail();
  return (
    <div className="pb-10">
      <ClaimBanner task={task} onReleased={() => caps.refreshTask()} />
      <div className="px-6 pb-2 pt-5">
        <AutoField singleLine value={task.title} onSave={(title) => caps.updateTask({ title }).catch(() => {})} className="font-display text-[24px] leading-tight text-fg" placeholder="Task title" />
      </div>

      <div className="px-6 pb-2">
        <Row label="Status">
          <StatusPicker />
        </Row>
        <Row field="priority" label="Priority">
          <PriorityPicker />
        </Row>
        <Row field="dueAt" label="Deadline">
          <DuePicker
            dueAt={task.dueAt}
            hasTime={task.dueHasTime}
            onChange={(dueAt) => {
              // a deadline moved before the start pulls the start along with it
              const day = dueDay(dueAt);
              const startAt = task.startAt && day && task.startAt > day ? day : undefined;
              save('dueAt', { dueAt, dueHasTime: !!dueAt && dueAt.length > 10, ...(startAt && { startAt }) });
            }}
          />
        </Row>
        <Row field="startAt" label="Start">
          <StartPicker startAt={task.startAt} dueAt={task.dueAt} onChange={(startAt) => save('startAt', { startAt })} />
        </Row>
        <Row field="repeat" label="Repeat">
          <RepeatPicker />
        </Row>
        <Row field="estimateMinutes" label="Estimate">
          <EstimatePicker task={task} project={project} onChange={(estimateMinutes) => save('estimateMinutes', { estimateMinutes })} />
        </Row>
        <Row field="timeSpent" label="Time spent">
          <TimeTracker />
        </Row>
        <Row field="tags" label="Tags">
          <TagEditor value={task.tags || []} onChange={(tags) => save('tags', { tags }).then(() => caps.refreshTags())} />
        </Row>
      </div>

      <div className="mx-6 h-px bg-line" />

      <Section field="description" title="Description">
        <AutoField field="description" value={task.description} onSave={(description) => save('description', { description })} minRows={3} placeholder="Add details, context, links…" className="text-[14px] leading-relaxed" />
      </Section>

      <Subtasks />

      <Section field="note" title="Note">
        <NoteField value={task.note} onSave={(note) => save('note', { note })} />
      </Section>
    </div>
  );
}

function Notice({ icon: Icon = AlertCircle, title, children, action }) {
  return (
    <div role="status" className="flex flex-col items-center gap-3 px-8 py-14 text-center">
      <span className="flex size-10 items-center justify-center rounded-full bg-hover text-muted">
        <Icon className="size-5" />
      </span>
      <h3 className="font-display text-[18px] text-fg">{title}</h3>
      <p className="max-w-[34ch] text-[13px] leading-relaxed text-muted">{children}</p>
      {action}
    </div>
  );
}

function Skeleton() {
  return (
    <div aria-busy="true" aria-label="Loading task" className="space-y-3 px-6 py-6">
      <div className="h-7 w-2/3 animate-pulse rounded bg-hover" />
      {[1, 2, 3, 4].map((i) => (
        <div key={i} className="h-9 animate-pulse rounded-lg bg-hover/70" />
      ))}
    </div>
  );
}

/**
 * The slide-over. `view` is one of
 *   { kind: 'task', task, project, columns }
 *   { kind: 'loading', id }
 *   { kind: 'unavailable', id, onBack, backLabel }  — the task is not viewable here any more; no actions are offered
 *   { kind: 'error', id, message, onRetry }
 */
export function TaskDetailSheet({ open, onClose, view, caps, projects = [], readOnly = false, onCloseAutoFocus }) {
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [pending, setPending] = useState(() => new Set());
  const task = view?.kind === 'task' ? view.task : null;
  const taskId = task?.id ?? view?.id ?? null;

  const sync = useMemo(() => createFieldSync(), [taskId]);
  useEffect(() => setConfirmDelete(false), [taskId]);

  const ctx = useMemo(() => {
    if (!task) return null;
    const key = (field) => `${task.id}:${field}`;
    return {
      task,
      project: view.project,
      columns: view.columns,
      projects,
      caps,
      readOnly,
      /** Save an autosaved field; the promise is remembered per field so hiding can wait for it. */
      save: (field, patch) => sync.track(field, caps.updateTask(patch)),
      track: (field, promise) => sync.track(field, promise),
      pendingField: (field) => pending.has(key(field)),
      /** Hide (after flushing a pending edit of the field) or restore one field. */
      async hide(field, hidden) {
        if (pending.has(key(field))) return;
        setPending((p) => new Set(p).add(key(field)));
        try {
          if (hidden) {
            try {
              await sync.flush(field);
            } catch (err) {
              toast.error(`Couldn’t save your ${FIELD_LABELS[field]} changes, so it stays visible. ${err?.message || ''}`.trim());
              return;
            }
          }
          await caps.setFieldHidden(field, hidden);
        } catch {
          // the adapter reported the failure and restored the last confirmed visibility
        } finally {
          setPending((p) => {
            const next = new Set(p);
            next.delete(key(field));
            return next;
          });
        }
      },
    };
  }, [task, view?.project, view?.columns, projects, caps, readOnly, sync, pending]);

  const header =
    task && ctx ? (
      <>
        <HiddenMenu />
        <Button size="sm" variant="ghost" disabled={readOnly} onClick={() => caps.archive().catch(() => {})}>
          <Archive className="size-3.5" /> Archive
        </Button>
        <Menu onOpenChange={(o) => o && caps.refreshProjects()}>
          <MenuTrigger asChild>
            <IconButton label="More" disabled={readOnly}>
              <MoreHorizontal className="size-4" />
            </IconButton>
          </MenuTrigger>
          <MenuContent>
            <MoveToProject />
            <MenuSeparator />
            <MenuItem
              danger
              onSelect={(e) => {
                if (!confirmDelete) {
                  e.preventDefault();
                  setConfirmDelete(true);
                } else caps.remove().catch(() => {});
              }}
            >
              <Trash2 /> {confirmDelete ? 'Click again to delete forever' : 'Delete permanently'}
            </MenuItem>
            <MenuSeparator />
            <div className="px-2.5 py-1.5 text-[11px] leading-relaxed text-faint">
              Created {fmt(task.createdAt)}
              <br />
              Updated {fmt(task.updatedAt)}
              {task.completedAt && (
                <>
                  <br />
                  Completed {fmt(task.completedAt)}
                </>
              )}
            </div>
          </MenuContent>
        </Menu>
      </>
    ) : null;

  let body = null;
  if (view?.kind === 'task' && ctx) {
    body = (
      // a disabled fieldset turns every native control read-only/disabled while offline
      <fieldset key={task.id} disabled={readOnly} className="m-0 min-w-0 border-0 p-0 [&_[role=button]]:data-[ro=true]:pointer-events-none" data-ro={readOnly || undefined}>
        <TaskBody />
      </fieldset>
    );
  } else if (view?.kind === 'loading') body = <Skeleton />;
  else if (view?.kind === 'unavailable')
    body = (
      <Notice title="This task is no longer available" action={<Button onClick={view.onBack}>{view.backLabel || 'Back to the list'}</Button>}>
        It may have been archived or deleted, or it was moved somewhere it can’t be shown here.
      </Notice>
    );
  else if (view?.kind === 'error')
    body = (
      <Notice title="Couldn’t load this task" action={<Button onClick={view.onRetry}>Try again</Button>}>
        {view.message}
      </Notice>
    );

  return (
    <DetailContext.Provider value={ctx}>
      <FieldSyncContext.Provider value={sync}>
        <Sheet open={open} onOpenChange={(o) => !o && onClose()} title={taskId != null ? `Task #${taskId}` : ''} header={header} onCloseAutoFocus={onCloseAutoFocus}>
          {body}
        </Sheet>
      </FieldSyncContext.Provider>
    </DetailContext.Provider>
  );
}
