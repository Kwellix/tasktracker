import { forwardRef, useEffect, useMemo, useState } from 'react';
import { Archive, Bell, Bot, CalendarDays, Check, ChevronDown, Download, Eye, EyeOff, GanttChart, House, LayoutGrid, List, Menu as MenuIcon, Paintbrush, Plus, Search, Sparkles, SquareKanban, X } from 'lucide-react';
import { dueInfo } from '../../../shared/due.js';
import { useBoard } from '../store';
import { THEMES } from '../themes';
import { ALL_PROJECTS_PATH, navigate, projectPath, useAllProjectsRoute } from '../router';
import { RemindersPanel } from './Reminders';
import { useChat } from './Chat';
import { AgentInboxSheet } from './AgentInbox';
import { ManageTagsDialog, TagFilter } from './Tags';
import { ProjectIcon } from './ProjectIcon';
import { promptInstall, useInstallState } from '../pwa';
import { Button, ColorDot, cx, IconButton, Menu, MenuContent, MenuItem, MenuLabel, MenuSeparator, MenuTrigger, Popover, PopoverContent, PopoverTrigger, Sheet, Tip } from './ui';

function useIsDesktop() {
  const query = '(min-width: 768px)';
  const [matches, setMatches] = useState(() => window.matchMedia(query).matches);
  useEffect(() => {
    const m = window.matchMedia(query);
    const update = () => setMatches(m.matches);
    update();
    m.addEventListener('change', update);
    return () => m.removeEventListener('change', update);
  }, []);
  return matches;
}

function ViewTabs({ view, mobile }) {
  return (
    <div
      className={cx(
        'inline-flex h-8 items-center rounded-lg border border-line bg-card/70 p-0.5 text-[12px]',
        mobile ? 'flex w-full text-[11.5px]' : 'max-w-full overflow-x-auto'
      )}
      role="radiogroup"
      aria-label="View"
    >
      {[
        ['board', 'Board', SquareKanban],
        ['list', 'List', List],
        ['timeline', 'Timeline', GanttChart],
        ['calendar', 'Calendar', CalendarDays],
      ].map(([key, label, Icon]) => (
        <button
          key={key}
          type="button"
          role="radio"
          aria-checked={view === key}
          onClick={() => useBoard.getState().setView(key)}
          className={cx(
            'inline-flex h-full items-center gap-1.5 rounded-md whitespace-nowrap transition-colors',
            mobile ? 'min-w-0 flex-1 justify-center px-1' : 'shrink-0 px-2.5',
            view === key ? 'bg-accent-soft font-medium text-fg' : 'text-muted hover:text-fg'
          )}
        >
          <Icon className="size-3.5 shrink-0" /> {label}
        </button>
      ))}
    </div>
  );
}

function SearchBox({ query, setQuery, searchRef, mobile }) {
  return (
    /* icon-only until used: click or press / to expand; searches every field of every task */
    <label
      title="Search everything (/)"
      className={cx(
        'relative flex h-8 cursor-text items-center overflow-hidden rounded-lg border transition-[width,background-color,border-color] duration-200 ease-out',
        mobile
          ? 'min-w-0 flex-1 border-line bg-card/70'
          : query
            ? 'w-64 border-line bg-card/70'
            : 'w-8 border-transparent hover:bg-hover focus-within:w-64 focus-within:border-line focus-within:bg-card/70'
      )}
    >
      <Search className="pointer-events-none absolute left-2 size-4 text-muted" />
      <input
        ref={searchRef}
        value={query}
        aria-label="Search all tasks"
        placeholder={mobile ? 'Search' : undefined}
        onChange={(e) => setQuery(e.target.value)}
        onKeyDown={(e) => e.key === 'Escape' && (setQuery(''), e.currentTarget.blur())}
        className="h-full w-full min-w-0 bg-transparent pl-8 pr-7 text-[13px] outline-none"
      />
      {query && (
        <button type="button" aria-label="Clear search" onClick={() => setQuery('')} className="absolute right-2 text-faint hover:text-fg">
          <X className="size-3.5" />
        </button>
      )}
    </label>
  );
}

function DueFilter({ dueFilter, setDueFilter, stats, mobile }) {
  return (
    <div
      className={cx(
        'inline-flex h-8 items-center rounded-lg border border-line bg-card/70 p-0.5',
        mobile ? 'flex w-full text-[11.5px]' : 'text-[12px]'
      )}
    >
      {[
        ['all', 'All'],
        ['week', 'Due this week'],
        ['overdue', 'Overdue'],
      ].map(([key, label]) => (
        <button
          key={key}
          type="button"
          onClick={() => setDueFilter(key)}
          className={cx(
            'h-full rounded-md whitespace-nowrap transition-colors',
            mobile ? 'min-w-0 flex-1 px-1' : 'px-2',
            dueFilter === key ? 'bg-accent-soft font-medium text-fg' : 'text-muted hover:text-fg'
          )}
        >
          {label}
          {key === 'overdue' && stats.overdue > 0 && <span className="ml-1 rounded-full bg-danger px-1.5 text-[10px] font-semibold text-card">{stats.overdue}</span>}
        </button>
      ))}
    </div>
  );
}

export const TopBar = forwardRef(function TopBar({ onOpenArchive }, searchRef) {
  const query = useBoard((s) => s.query);
  const dueFilter = useBoard((s) => s.dueFilter);
  const { setQuery, setDueFilter, setQuickAdd } = useBoard.getState();
  const columns = useBoard((s) => s.columns);
  const tasks = useBoard((s) => s.tasks);
  const projects = useBoard((s) => s.projects);
  const tagFilter = useBoard((s) => s.tagFilter);
  const view = useBoard((s) => s.view);
  const allProjects = useAllProjectsRoute();
  const isDesktop = useIsDesktop();
  const pendingProposals = useBoard((s) => s.proposals.length);
  const { plan: installPlan } = useInstallState();
  const [manageTags, setManageTags] = useState(false);
  const [menuOpen, setMenuOpen] = useState(false);
  const [inboxOpen, setInboxOpen] = useState(false);
  const [remindersOpen, setRemindersOpen] = useState(false);
  const [themeOpen, setThemeOpen] = useState(false);
  const [installOpen, setInstallOpen] = useState(false);
  const afterMenu = (fn) => setTimeout(fn, 0);

  // tags used on this board, most used first
  const boardTags = useMemo(() => {
    const counts = new Map();
    for (const t of tasks) for (const name of t.tags || []) counts.set(name, (counts.get(name) || 0) + 1);
    return [...counts].map(([name, count]) => ({ name, count })).sort((a, b) => b.count - a.count || a.name.localeCompare(b.name));
  }, [tasks]);

  const boardStats = useMemo(() => {
    const doneCols = new Set(columns.filter((c) => c.isDone).map((c) => c.id));
    const hiddenCols = new Set(columns.filter((c) => c.hidden).map((c) => c.id));
    let open = 0;
    let overdue = 0;
    let week = 0;
    for (const t of tasks) {
      if (doneCols.has(t.columnId) || hiddenCols.has(t.columnId)) continue;
      open++;
      const info = dueInfo(t.dueAt, t.dueHasTime);
      if (info?.tone === 'overdue') overdue++;
      if (info && info.days <= 7) week++;
    }
    return { open, overdue, week };
  }, [columns, tasks]);

  const allStats = useMemo(() => {
    const active = projects.filter((p) => !p.archived);
    return active.reduce(
      (acc, p) => ({
        open: acc.open + (p.stats?.open ?? 0),
        overdue: acc.overdue + (p.stats?.overdue ?? 0),
        week: acc.week + (p.stats?.dueWeek ?? 0),
      }),
      { open: 0, overdue: 0, week: 0 }
    );
  }, [projects]);

  const stats = allProjects ? allStats : boardStats;
  const firstColumn = columns.find((c) => !c.hidden && !c.isDone) || columns.find((c) => !c.hidden);
  const newTask = () => {
    if (view !== 'board') useBoard.getState().setView('board');
    if (firstColumn) setQuickAdd(firstColumn.id);
  };

  const actionsMenu = (
    <MenuContent className="w-[min(88vw,260px)]">
      <MenuLabel>Actions</MenuLabel>
      <MenuItem onSelect={() => afterMenu(() => setInboxOpen(true))}>
        <Bot /> <span className="flex-1">Agent requests</span>
        {pendingProposals > 0 && <span className="rounded-full bg-accent px-1.5 text-[10px] font-semibold leading-4 text-accent-fg">{pendingProposals}</span>}
      </MenuItem>
      <MenuItem onSelect={() => afterMenu(() => useChat.setState({ open: true }))}>
        <Sparkles /> Ask about your tasks
      </MenuItem>
      <MenuItem onSelect={() => afterMenu(() => setRemindersOpen(true))}>
        <Bell /> Reminders
      </MenuItem>
      <MenuItem onSelect={() => afterMenu(() => setThemeOpen(true))}>
        <Paintbrush /> Theme
      </MenuItem>
      {installPlan.visible && (
        <MenuItem onSelect={() => (installPlan.kind === 'native' ? promptInstall() : afterMenu(() => setInstallOpen(true)))}>
          <Download /> {installPlan.kind === 'native' ? 'Install app' : installPlan.title}
        </MenuItem>
      )}
      {!allProjects && (
        <>
          <MenuSeparator />
          <MenuItem onSelect={() => afterMenu(onOpenArchive)}>
            <Archive /> Archived tasks
          </MenuItem>
        </>
      )}
    </MenuContent>
  );

  const overlays = (
    <>
      <AgentInboxSheet open={inboxOpen} onOpenChange={setInboxOpen} />
      <Sheet open={remindersOpen} onOpenChange={setRemindersOpen} title="Reminders" width={420}>
        <div className="p-4">
          <RemindersPanel />
        </div>
      </Sheet>
      <Sheet open={themeOpen} onOpenChange={setThemeOpen} title="Theme" width={640}>
        <div className="p-4">
          <ThemeGrid />
        </div>
      </Sheet>
      <Sheet open={installOpen} onOpenChange={setInstallOpen} title={installPlan.title || 'Install Task Tracker'} width={480}>
        <div className="p-5 text-[13px] leading-relaxed text-muted">
          <p>{installPlan.message}</p>
          {installPlan.steps?.length > 0 && (
            <ol className="mt-3 list-decimal space-y-1 pl-5 text-fg">
              {installPlan.steps.map((s) => (
                <li key={s}>{s}</li>
              ))}
            </ol>
          )}
        </div>
      </Sheet>
    </>
  );

  if (!isDesktop) {
    return (
      <>
        <header className="flex min-w-0 flex-col gap-2.5 px-4 pb-3 pt-3">
          <div className="flex min-w-0 items-center gap-2">
            <Tip label="Home">
              <button type="button" aria-label="Home" onClick={() => navigate('/')} className="shrink-0 rounded-[10px] transition-transform hover:scale-105 active:scale-95">
                <Logo />
              </button>
            </Tip>
            <div className="min-w-0 flex-1 leading-tight">
              <ProjectSwitcher />
              <p className="truncate text-[12px] text-muted">
                {stats.open} open
                {stats.overdue > 0 && <span className="text-danger"> · {stats.overdue} overdue</span>}
                {stats.week > 0 && <span> · {stats.week} due this week</span>}
              </p>
            </div>
            {!allProjects && (
              <Button variant="primary" onClick={newTask} aria-label="New task" title="New task" className="h-8 shrink-0 px-2">
                <Plus className="size-4" />
              </Button>
            )}
            <Menu open={menuOpen} onOpenChange={setMenuOpen}>
              <MenuTrigger asChild>
                <IconButton label="More actions" className="relative shrink-0">
                  <MenuIcon className="size-4" />
                  {pendingProposals > 0 && (
                    <span className="absolute -right-0.5 -top-0.5 flex h-4 min-w-4 items-center justify-center rounded-full bg-accent px-1 text-[10px] font-semibold leading-none text-accent-fg">{pendingProposals}</span>
                  )}
                </IconButton>
              </MenuTrigger>
              {actionsMenu}
            </Menu>
          </div>

          <ViewTabs view={view} mobile />

          {view !== 'calendar' && (
            <>
              <div className="flex min-w-0 items-center gap-2">
                <SearchBox query={query} setQuery={setQuery} searchRef={searchRef} mobile />
                <TagFilter
                  names={boardTags}
                  selected={tagFilter}
                  onToggle={(name) => useBoard.getState().toggleTagFilter(name)}
                  onClear={() => useBoard.getState().clearTagFilter()}
                  onManage={() => setManageTags(true)}
                />
                {!allProjects && view === 'board' && <HiddenColumns />}
              </div>
              <DueFilter dueFilter={dueFilter} setDueFilter={setDueFilter} stats={stats} mobile />
              <ManageTagsDialog open={manageTags} onClose={() => setManageTags(false)} />
            </>
          )}
        </header>

        {overlays}
      </>
    );
  }

  return (
    <>
      <header className="flex flex-wrap items-center gap-x-4 gap-y-3 px-6 pb-4 pt-5 lg:grid lg:grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] lg:gap-x-2">
        <div className="flex min-w-0 items-center gap-3">
          <Tip label="Home">
            <button type="button" aria-label="Home" onClick={() => navigate('/')} className="rounded-[10px] transition-transform hover:scale-105 active:scale-95">
              <Logo />
            </button>
          </Tip>
          <div className="min-w-0 leading-tight min-[1180px]:min-w-[350px]">
            <ProjectSwitcher />
            <p className="truncate text-[12px] text-muted">
              {stats.open} open
              {stats.overdue > 0 && <span className="text-danger"> · {stats.overdue} overdue</span>}
              {stats.week > 0 && <span> · {stats.week} due this week</span>}
            </p>
          </div>
        </div>

        <div className="order-2 flex shrink-0 justify-center lg:order-none lg:col-start-2 lg:row-start-1">
          <ViewTabs view={view} />
        </div>

        <div className="order-3 flex min-w-0 flex-1 flex-wrap items-center justify-end gap-1 lg:order-none lg:col-start-3 lg:row-start-1">
          {/* the calendar has its own list to filter; the board's filters don't apply to it */}
          {view !== 'calendar' && (
            <>
              <SearchBox query={query} setQuery={setQuery} searchRef={searchRef} />
              <DueFilter dueFilter={dueFilter} setDueFilter={setDueFilter} stats={stats} />
              <TagFilter
                names={boardTags}
                selected={tagFilter}
                onToggle={(name) => useBoard.getState().toggleTagFilter(name)}
                onClear={() => useBoard.getState().clearTagFilter()}
                onManage={() => setManageTags(true)}
              />
              <ManageTagsDialog open={manageTags} onClose={() => setManageTags(false)} />
            </>
          )}

          {!allProjects && view === 'board' && <HiddenColumns />}

          <div className="flex shrink-0 items-center gap-1">
            <Menu open={menuOpen} onOpenChange={setMenuOpen}>
              <MenuTrigger asChild>
                <IconButton label="More actions" className="relative h-8 w-8 shrink-0">
                  <MenuIcon className="size-4" />
                  {pendingProposals > 0 && (
                    <span className="absolute -right-0.5 -top-0.5 flex h-4 min-w-4 items-center justify-center rounded-full bg-accent px-1 text-[10px] font-semibold leading-none text-accent-fg">{pendingProposals}</span>
                  )}
                </IconButton>
              </MenuTrigger>
              {actionsMenu}
            </Menu>

            {!allProjects && (
              <Button variant="primary" onClick={newTask}>
                <Plus className="size-4" /> New task <span className="ml-0.5 rounded bg-accent-fg/15 px-1 font-mono text-[10px]">N</span>
              </Button>
            )}
          </div>
        </div>
      </header>
      {overlays}
    </>
  );
});

/** Current project name; opens a list to jump to another project or back home. */
function ProjectSwitcher() {
  const project = useBoard((s) => s.project);
  const projects = useBoard((s) => s.projects);
  const allProjects = useAllProjectsRoute();
  const [open, setOpen] = useState(false);
  const active = useMemo(() => projects.filter((p) => !p.archived), [projects]);
  return (
    <Popover
      open={open}
      onOpenChange={(o) => {
        setOpen(o);
        if (o) useBoard.getState().loadHome();
      }}
    >
      <PopoverTrigger asChild>
        <button type="button" className="group -ml-1 flex min-w-0 max-w-full items-center gap-2 rounded-lg px-1 py-0.5 text-left hover:bg-hover">
          {allProjects ? (
            <LayoutGrid className="size-5 shrink-0 text-accent" />
          ) : (
            <ProjectIcon project={project} className="text-[20px]" imageClassName="size-5 rounded-md" />
          )}
          <h1 tabIndex={-1} className="font-display min-w-0 break-words text-[20px] text-fg outline-none sm:text-[22px]">{allProjects ? 'All projects' : (project?.name ?? ' ')}</h1>
          <ChevronDown className="size-4 shrink-0 text-faint transition-transform group-data-[state=open]:rotate-180" />
        </button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-72 p-1.5">
        <button
          type="button"
          onClick={() => (setOpen(false), navigate('/'))}
          className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-[13px] text-muted hover:bg-hover hover:text-fg"
        >
          <House className="size-4" /> Home
        </button>
        <button
          type="button"
          onClick={() => (setOpen(false), navigate(ALL_PROJECTS_PATH))}
          className={cx('flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-[13px] hover:bg-hover', allProjects ? 'font-medium text-fg' : 'text-muted hover:text-fg')}
        >
          <LayoutGrid className="size-4" /> All projects
          {allProjects && <Check className="ml-auto size-3.5 text-accent" />}
        </button>
        <div className="my-1 h-px bg-line" />
        <div className="max-h-[50vh] overflow-y-auto">
          {active.map((p) => (
            <button
              key={p.id}
              type="button"
              onClick={() => (setOpen(false), navigate(projectPath(p.id)))}
              className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-[13px] hover:bg-hover"
            >
              <span className="flex w-5 shrink-0 items-center justify-center text-[16px] leading-none">
                <ProjectIcon project={p} imageClassName="size-5 rounded-md" />
              </span>
              <span className="min-w-0 flex-1 truncate">{p.name}</span>
              <span className="text-[11px] tabular-nums text-faint">{p.stats.open}</span>
              {!allProjects && p.id === project?.id && <Check className="size-3.5 text-accent" />}
            </button>
          ))}
        </div>
        <div className="my-1 h-px bg-line" />
        <button
          type="button"
          onClick={() => {
            setOpen(false);
            useBoard.setState({ newProjectOpen: true });
            navigate('/');
          }}
          className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-[13px] text-muted hover:bg-hover hover:text-fg"
        >
          <Plus className="size-4" /> New project
        </button>
      </PopoverContent>
    </Popover>
  );
}

/** Brand mark (see docs/brand), tinted with the active theme's accent. */
export function Logo() {
  return (
    <svg viewBox="0 0 64 64" className="size-9 shrink-0 drop-shadow-sm" role="img" aria-label="TaskTracker">
      <rect width="64" height="64" rx="15" fill="var(--accent)" />
      <rect x="13" y="15" width="9" height="34" rx="3" fill="var(--accent-fg)" />
      <rect x="27" y="15" width="9" height="22" rx="3" fill="var(--accent-fg)" fillOpacity=".55" />
      <path d="M40.5 33.5 L45.5 39 L53 26" fill="none" stroke="var(--accent-fg)" strokeWidth="5.5" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

function HiddenColumns() {
  const columns = useBoard((s) => s.columns);
  const hidden = useMemo(() => columns.filter((c) => c.hidden), [columns]);
  const tasks = useBoard((s) => s.tasks);
  const updateColumn = useBoard((s) => s.updateColumn);
  if (!hidden.length) return null;
  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button variant="ghost">
          <EyeOff className="size-4" /> Hidden <span className="rounded-full bg-hover px-1.5 text-[11px] tabular-nums">{hidden.length}</span>
        </Button>
      </PopoverTrigger>
      <PopoverContent className="w-64 p-1.5">
        <p className="px-2 pb-1.5 pt-1 text-[11px] font-medium uppercase tracking-wider text-faint">Hidden columns</p>
        {hidden.map((c) => (
          <div key={c.id} className="flex items-center gap-2 rounded-lg px-2 py-1.5 hover:bg-hover">
            <ColorDot color={c.color} />
            <span className="flex-1 truncate text-[13px]">{c.name}</span>
            <span className="text-[11px] text-faint">{tasks.filter((t) => t.columnId === c.id).length} tasks</span>
            <Button size="sm" variant="outline" onClick={() => updateColumn(c.id, { hidden: false })}>
              <Eye className="size-3.5" /> Show
            </Button>
          </div>
        ))}
      </PopoverContent>
    </Popover>
  );
}

/** The theme swatches; used by the popover and by the narrow-screen sheet. */
export function ThemeGrid() {
  const theme = useBoard((s) => s.theme);
  const setTheme = useBoard((s) => s.setTheme);
  return (
    <>
      <p className="mb-2 px-1 text-[11px] font-medium uppercase tracking-wider text-faint">Theme</p>
      <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
        {THEMES.map((t) => {
          const [bg, card, ink, accent] = t.swatch;
          return (
            <button
              key={t.id}
              type="button"
              onClick={() => setTheme(t.id)}
              className={cx('group overflow-hidden rounded-xl border text-left transition-all hover:-translate-y-0.5', theme === t.id ? 'border-accent ring-2 ring-accent/30' : 'border-line hover:border-line-strong')}
            >
              <div className="flex h-14 gap-1 p-2" style={{ background: bg }}>
                {[0.9, 0.6, 0.35].map((h, i) => (
                  <div key={i} className="flex flex-1 flex-col gap-1 rounded-md p-1" style={{ background: `color-mix(in oklab, ${ink} 6%, ${bg})` }}>
                    <div className="h-1.5 rounded-sm" style={{ background: card, width: `${h * 100}%`, boxShadow: `0 0 0 1px color-mix(in oklab, ${ink} 10%, transparent)` }} />
                    {i === 0 && <div className="h-1.5 w-2/3 rounded-sm" style={{ background: accent }} />}
                  </div>
                ))}
              </div>
              <div className="flex items-center gap-2 px-2.5 py-2">
                <div className="min-w-0 flex-1">
                  <div className="text-[12.5px] font-medium text-fg">{t.name}</div>
                  <div className="truncate text-[11px] text-faint">{t.tagline}</div>
                </div>
                {theme === t.id && <Check className="size-4 shrink-0 text-accent" />}
              </div>
            </button>
          );
        })}
      </div>
    </>
  );
}

export function ThemePicker() {
  return (
    <Popover>
      <Tip label="Theme">
        <PopoverTrigger asChild>
          <IconButton aria-label="Theme">
            <Paintbrush className="size-4" />
          </IconButton>
        </PopoverTrigger>
      </Tip>
      <PopoverContent className="max-h-[min(85vh,640px)] w-[min(94vw,600px)] overflow-y-auto p-3">
        <ThemeGrid />
      </PopoverContent>
    </Popover>
  );
}
