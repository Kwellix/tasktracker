<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/logo-wordmark-dark.svg" />
  <img src="docs/brand/logo-wordmark-light.svg" height="64" alt="TaskTracker" />
</picture>

<br />

### The local-first task board for you and your AI agents.

Claude and Cursor plan and update tasks over MCP. **Agents propose, you approve**: every change waits for one tap.<br />
Working with agents stays low-effort: one calm board, changes in plain words, nothing leaving your machine.

[![MCP](https://img.shields.io/badge/MCP-26_tools-8a63d2)](#-work-with-your-ai-agents-mcp)
[![Local-first](https://img.shields.io/badge/local--first-one_SQLite_file-0f80cc?logo=sqlite&logoColor=white)](#-who-its-for)
[![AI](https://img.shields.io/badge/assistant-chat_%C2%B7_voice_%C2%B7_approvals-10a37f)](#-the-built-in-assistant)
[![Node](https://img.shields.io/badge/node-%E2%89%A522.13-3c873a?logo=node.js&logoColor=white)](https://nodejs.org)
[![License: MIT](https://img.shields.io/badge/license-MIT-yellow.svg)](LICENSE)
[![PRs welcome](https://img.shields.io/badge/PRs-welcome-ff69b4.svg)](CONTRIBUTING.md)

<br />

<img src="docs/screenshots/demo.gif" alt="An AI agent connected over MCP asks to add a task, complete one and add a subtask; nothing changes until each request is approved in the app, then the board updates" width="100%" />

<sub>A real MCP connection (a scripted demo agent) asking for three changes. Nothing moves until they're approved.</sub>

</div>

<br />

<table>
<tr>
<td width="33%" valign="top">

### 🤖 Agents work on your board
Claude Code, Cursor and any MCP client get **26 tools** to plan work, book time on your calendar, break it into subtasks, log progress and finish tasks, through the same rules you use.

</td>
<td width="33%" valign="top">

### ✅ You stay in charge
**Agents propose, you approve.** Changes from agents and from the built-in assistant wait on an approval card, in plain words, until you tap **Apply**. Trust an agent? Let it apply right away.

</td>
<td width="33%" valign="top">

### 🏠 It stays on your machine
**One SQLite file.** No account, no cloud, no telemetry. Pair it with Ollama or LM Studio and even the AI runs locally.

</td>
</tr>
</table>

## 💭 Why I built this

In the agentic AI era, the hard part isn't getting AI to do work. It's keeping up with it. Every new agent is one more thing to watch, one more place where work happens, one more stream of updates to read.

I wanted the opposite: a task board that gets **calmer** as AI gets more capable. One place where my agents and I share the same list, where I can see what happened at a glance, where nothing changes behind my back, and where the screen stays quiet enough to think. Task Tracker is that board.

## 🙋 Who it's for

| You are… | What Task Tracker gives you |
| --- | --- |
| **A developer working with coding agents** | Your agent plans the work, breaks it into subtasks, logs progress and completes tasks over MCP. You approve its changes in one tap and see everything on one board. |
| **Privacy-first** | Everything local: one SQLite file, no account. Run the assistant on Ollama or LM Studio and nothing leaves your machine. |
| **Easily overwhelmed by tools** | Four columns, no Save buttons, deadlines in plain words, and an assistant you can ask "What should I focus on today?", by typing or by voice. |
| **An AI power user** | Humans, the assistant and agents all go through one data layer, so the rules always match. Plan on a timeline and drag to reschedule. |

**Who it's not for:** teams that need shared boards and permissions, sync across devices through a cloud account, or enterprise project management with resource planning. Task Tracker is for individuals who want calm over features, local over cloud, and AI as a helper rather than a replacement.

## 🧘 Calm, defined

"Calm" isn't a mood here; it's a set of promises:

- **Four columns to start**, not a workflow designer.
- **Everything autosaves.** There's no Save button anywhere.
- **Deadlines read like a person wrote them:** *Due in 3h*, *Overdue by 2d*.
- **Agents ask first.** Their changes wait for your OK, spelled out in plain words, and you approve them in one tap.
- **No lock states to manage:** an agent's "working on it" marker expires on its own, and stale changes are flagged before you approve them.
- **The assistant proposes, you approve**, and it can't delete anything.
- **Agents show up where you already look:** on the board, live, with no extra dashboard to check.
- **Each reminder fires once**, and a burst arrives as a single summary.
- **Errors are plain sentences** with a next step, never a stack trace.
- **What you don't need is folded away:** undated tasks, hidden columns and the archive stay out of sight until you ask.

## Quick start

```bash
git clone https://github.com/Parv17k/tasktracker.git
cd tasktracker
npm install                 # installs UI dependencies and builds the UI
cargo build --release --locked
npm start                   # → http://localhost:1717
```

That's it. No database to install and no config files. The backend is Rust (Axum) with SQLite bundled into the binary; Node is needed only to build the React UI. Requires the Rust toolchain pinned in `rust-toolchain.toml` (**1.100.1**; crate MSRV 1.85) and Node **22.13+** for the build. An existing `~/.tasktracker/tasktracker.db` from the Node version is opened and upgraded in place.

## 🤖 Work with your AI agents (MCP)

Task Tracker ships with a [Model Context Protocol](https://modelcontextprotocol.io) server, so your agent can keep track of its own work, or yours.

**Claude Code**

```bash
claude mcp add tasktracker -- /absolute/path/to/tasktracker/target/release/tasktracker mcp
```

**Claude Desktop, Cursor, Windsurf and other MCP clients**

```json
{
  "mcpServers": {
    "tasktracker": {
      "command": "/absolute/path/to/tasktracker/target/release/tasktracker",
      "args": ["mcp"]
    }
  }
}
```

Then just ask:

> *"What's overdue across all my projects?"*
> *"Break task #3 into subtasks, tag it #backend and move it to In Progress."*
> *"Log what you just did on #12 and mark it complete."*
> *"Fit my high-priority tasks into my free time this week."*

<details>
<summary><b>All 26 MCP tools</b></summary>

| Tool | What it does |
| --- | --- |
| `list_projects` | Every project with priority, tags, task counts per column and deadlines. A good first call |
| `create_project` | New project with its own board, priority, tags and optional hourly rate |
| `update_project` | Rename, re-icon, set priority or hourly rate, or add/remove tags |
| `get_board` | Columns and tasks of one project (`project: "website"`, fuzzy) |
| `list_tasks` | Search across all projects or one: column, text, `tag`, `due_within_days`, `overdue`, archived |
| `get_task` | Full details, including subtask ids |
| `create_task` | Project, column, title, description, note (Markdown), priority, start and due dates, estimate, `repeat`, subtasks, tags |
| `update_task` | Change any field incl. `estimate` and `repeat` (`""` clears dates, the estimate or the repeat), `add_tags` / `remove_tags` |
| `move_task` | Move by column name (fuzzy: `"in prog"` works) or id, or to another `project` |
| `complete_task` | Move to the done column, optionally appending a summary. A repeating task adds its next one |
| `archive_task` | Archive, or restore with `archived: false` |
| `append_note` | Add a timestamped line to the note (great for progress logs) |
| `add_subtasks` | Add checklist items |
| `update_subtask` | Check, uncheck or rename a subtask |
| `delete_subtask` | Remove a subtask |
| `track_time` | Start or stop the time-spent timer |
| `list_columns` | A project's columns with ids, hidden flags and the done column |
| `list_tags` | Every tag with how many tasks and projects use it |
| `get_request` | Whether a change request was approved, and the ids of anything it created |
| `claim_task` | Mark a task as being worked on (a lease, not a lock; see below) |
| `release_task` | Remove your "working on it" marker |
| `get_calendar` | Working hours, blocks (with ids), free time per day, and whether the work due fits |
| `plan_time` | Suggest a schedule: fits open tasks' remaining estimates into free time (`priority`, `project`, `tasks`, `from`/`to`). Each session is reviewed before it's booked |
| `block_time` | Add a meeting (`busy`), task time (`task`, with `task_id`) or time off (`off`); can repeat |
| `update_block` | Move or edit a block; for a repeating one, `occurrence` with `scope: "one"` or `"all"` |
| `delete_block` | Remove a block, or one `occurrence` of a repeating one |

</details>

### ✋ Agents ask first

By default, an agent can read everything but **can't change your board on its own**. Each write becomes a request in the 🤖 **Agent requests** inbox:

- A gentle toast tells you *"Claude Code wants to make 3 changes"*; nothing interrupts you more than that.
- Each change is spelled out in plain words, with a checkbox. Untick what you don't want, then **Apply**, or **Dismiss** the lot.
- The agent is told what happened (`get_request`), including the ids of anything it created, so it can carry on.
- Trust an agent? Switch the inbox to **Apply right away** and its changes land directly, live on the board.

### 🤝 When two agents touch the same card

Things stay predictable without locks to babysit:

- **"Working on it" claims, not locks.** An agent can mark a card it's working on; the card shows *🤖 Claude Code is working on this*. Other agents still get through, but they're told, and their requests are flagged for you.
- **Claims can't get stuck.** They expire after 30 minutes unless the agent keeps touching the card, vanish the moment the agent disconnects, clear when the card is done or archived, and you can **Release** one anytime. You can always edit a claimed card yourself.
- **No stale overwrites.** Each request remembers the values it would replace. If you (or another agent) changed them since the agent asked, the change is flagged *"The title changed since Claude Code asked"* and starts unticked.
- **Everything else is simple:** writes are one SQLite transaction at a time, edits only touch the fields they name, and notes are append-only, so two agents logging progress both keep their lines.

The MCP server works on the same SQLite file as the app, so agents can read your board even when the web server isn't running. When it is, open tabs **update live** within about half a second.

## ✨ The built-in assistant

Click ✨ in the top bar. Connect any OpenAI-compatible provider once (one-click presets for **OpenAI, OpenRouter, Groq, Ollama and LM Studio**), and your board gains an assistant.

<table>
<tr>
<td width="50%" valign="top">

### 💬 Ask
- **Grounded answers**: every question carries a compact snapshot of your projects, columns and tasks, with deadlines, start dates, priorities, tags, subtasks and tracked time. The project you have open comes first.
- **Streams as it thinks**, with a Stop button. The conversation follows you between pages.
- **Clear when something's wrong**: if the provider is down, the key is wrong or the URL is off, you get a plain sentence and a next step, never an error dump.

</td>
<td width="50%" valign="top">

### ✅ Act, with your approval
- Ask it to **create, move, reschedule, reprioritise, tag or complete** tasks, add subtasks or notes, or set up projects.
- It answers with an **approval card** listing each change in plain words. Untick anything you don't want, then **Apply**.
- Every change is checked against the same rules as the board, applied **all-or-nothing**, and it **can't delete** anything.

</td>
</tr>
<tr>
<td valign="top">

### 🎙️ Talk
- Tap the **mic** and speak. It stops listening when you pause. Or **hold Space** to talk and let go to send.
- Turn on **read answers aloud** 🔊 to hear the reply.
- Asked by voice? The mic reopens after each answer, for a **hands-free** conversation. Proposed changes pause it so you can review them.
- Uses your provider's speech models (e.g. Whisper) if you set them, or your browser's built-in speech.

</td>
<td valign="top">

### 🔌 Let agents do the work
- A first-class **MCP server** turns Task Tracker into shared memory for your coding agent.
- Agents **plan** (tasks and subtasks), **report** (timestamped notes) and **finish** (complete with a summary).
- Their changes appear on your board within about half a second.
- Humans, the chat and agents all go through **one data layer**, so the rules always match.

</td>
</tr>
</table>

<div align="center">
<img src="docs/screenshots/chat.png" alt="Asking Task Tracker what to focus on today: the assistant ranks tasks due in the next few hours, due today, and overdue" width="100%" />
<br /><sub>"What should I focus on today?" A real, unedited answer from a self-hosted open model, grounded in the board behind it.</sub>
</div>

<br />

<div align="center">
<img src="docs/screenshots/chat-board.png" alt="Asking the AI to summarize a project from inside its board, in the Rosé Pine theme" width="100%" />
<br /><sub>"Summarize this project", asked from inside a board in the Rosé Pine theme. Also a real answer.</sub>
</div>

<br />

> 🔒 **What leaves your machine?** Only when you ask: a summary of your tasks (and, by voice, your recording) goes to the provider you chose. Your API key is stored locally and never reaches the browser, which only ever sees `…last4`. Point it at Ollama or LM Studio and even that stays local.

## 🎯 Features

### 🗂️ Every project at a glance

<img src="docs/screenshots/home.png" alt="Task Tracker home page with every project, its priority, tags and status at a glance" width="100%" />

- **Totals and status breakdown** for each project, with a progress ring, overdue and due-this-week counts
- **Coming up** (collapsible strip above the projects): everything due in the next 7 days across *all* projects; click a card to open that task. The show/hide state is remembered on this device.
- **Priority and tags on projects**: mark what matters most, and filter the home page by tag (`work`, `personal`, `Q4`…)
- **Drag projects to reorder them**, or **sort by priority** (urgent first); create, edit, archive or delete them. New projects start with four columns, or copy another project's. In the project dialog, **Priority**, **Tags** and **Hourly rate** are collapsed by default with a current-value summary; the icon can be any emoji you type or an image link (`http://`/`https://`) that the server downloads (PNG, JPEG, GIF or WebP up to 2 MB, stored in SQLite and served as `/api/projects/:id/icon`) — replacing the image overwrites the project's single stored blob and changes its URL version, and choosing/removing the emoji deletes the stored image. Project cards' **⋯** actions button is always visible on touch phones and appears on hover/focus on desktop.

### 📋 List view: scan a project at a glance

Every project switches between **Board · List · Timeline · Calendar**. **List** shows the project's tasks grouped by column in a compact vertical list with priority and deadline, keeping the same search, tag and due filters; click any row to open the shared task panel. Hidden columns stay hidden. It is handy on a phone or when you want to read down a long backlog instead of scanning columns.

The project switcher's **All projects** entry (or the Home **Open tasks** tile) opens `/p/all`: the same project screen, but for every active project together. It has the same **Board · List · Timeline · Calendar** views and filters. Cards and rows carry a small project badge; all-projects **Board** and **List** group by status across projects (two projects' Open columns share one Open board column and one List section, while unique statuses keep their own). Dragging a card into a merged Board column moves it to the matching status in the task's own project (or leaves it unchanged if that project has no such status). The project switcher jumps to a specific project; project-only controls such as New task, Add column, column menus and Archive are hidden. Details open over the screen at `/p/all?task=:id`, and old `/tasks/open` links redirect there.

### 🗓️ Timeline: plan across time, drag to reschedule

<img src="docs/screenshots/timeline.png" alt="A project's timeline: bars from start date to deadline, diamonds for deadlines, today marked, overdue items in red" width="100%" />

Switch any board to **Timeline**. It's a Gantt chart without the clutter:

- **A bar from start to deadline**, or a ◆ when a task only has a deadline, grouped by column and coloured to match it
- **Drag to reschedule**: move a bar, drag its ends to change dates, or pull a ◆ out into a bar. Arrow keys work too, and times of day are kept
- **Today is always in view**; overdue items are red with "Overdue 2d"; finished ones fade
- **Weeks** or **Months** zoom, and the board's search, tag and deadline filters apply

<img src="docs/screenshots/home-timeline.png" alt="The home-page timeline: one row per project with a diamond for every deadline, one project expanded to its tasks" width="100%" />

On the home page, switch **Projects** to **Timeline** to see every project at once: one row each, with a ◆ for every deadline, so busy weeks stand out. Expand a project to see and reschedule its tasks right there.

### 📅 Calendar: block your time, then plan into what's free

<img src="docs/screenshots/calendar-plan.png" alt="The week view with working hours, a repeating standup, a client meeting and a day off, and a suggested plan shown as dashed sessions waiting to be booked" width="100%" />

Open **Calendar** from the home page (every project) or a board's **Board · List · Timeline · Calendar** switch (that project's tasks). Day, week and month views.

- **Working hours** for each day, with breaks (presets like *Mon–Fri 9–6, lunch 1–2*). Time outside them is shaded, and plans only use them.
- **Block time**: drag across empty time for a meeting or appointment, double-click the all-day row for time off. Drag a block to move it, pull its bottom edge to resize it. Blocks can repeat (every weekday, every week…) until a date; change or delete just one event, or the whole series.
- **Book time for a task**: drag it from **To plan** onto the calendar. It books what's left of its estimate (estimate − tracked − already booked), up to one session.
- **See what fits**: every day shows its free time; when more estimated work is due by a day than you have free time before it, the day says how much it's over.
- ✨ **Plan my week**: fits what's left of your tasks into free working time, most important first (priority, then deadline), never before a start date or after a deadline, in sessions of at most 2 hours (adjustable). The plan shows dashed; click a session to leave it out, then **Book**. It also says what didn't fit and which tasks need an estimate.
- **Ask the assistant** *"fit my high-priority tasks into my free time this week"*, *"block 2–3pm tomorrow for the dentist"* or *"I'm off next Friday"*. Every booking appears on the approval card.
- **Reminders** a few minutes before meetings and task time (on by default, 5–30 min).

Your calendar lives in the same local database as your tasks. It doesn't sync with Google or Apple calendars.

### 📋 A board that adapts to you

<img src="docs/screenshots/board-paper.png" alt="A project board in the Paper theme with tags, priorities, deadlines and subtask progress" width="100%" />

<table>
<tr>
<td width="50%" valign="top">

#### Columns your way
- Default columns: **Open → In Progress → Follow-up → Done**
- Add, rename and recolour columns, **drag them by the header to reorder**, and choose which one means "done"
- **Removing a column that still has tasks asks first**: move them elsewhere, or hide the column for later
- Smooth drag & drop with clear grab handles

</td>
<td width="50%" valign="top">

#### Rich, frictionless cards
- Title, description, **subtasks** with a progress bar (drag to reorder), and a **Markdown note** with Mermaid diagrams
- **Priority** from Low to Urgent, colour **tags** (click one to filter the board), and an optional **estimate** (XS–XL or exact)
- **Archive** with one click (with Undo); restore or delete from the archive
- **Move to another project** from the panel's ⋯ menu; it keeps its status where the column names match
- **Search** finds text in any field, including tags

</td>
</tr>
<tr>
<td valign="top">

#### ⏰ Deadlines that speak human
- Pick a date with an optional time, or a preset: *Today*, *Tomorrow*, *In 2 days*, *Next week*
- Cards read **Due today**, **Due in 3h**, **Due next week** or **Overdue by 2d**, updated live
- An optional **start date** turns a task into a span on the timeline
- **Repeating tasks**: every day, weekday, week, 2 weeks, month or year. Finish one and the next appears with its dates moved on, never already overdue
- **Due this week** and **Overdue** filters, and a start/pause **time tracker** on every task

</td>
<td valign="top">

#### ⌨️ Keyboard-friendly quick add
Press <kbd>N</kbd> and type naturally:

```
Send invoice to Acme @fri !high #finance ~2h
```

- `@today` `@tomorrow` `@mon`…`@sun` `@nextweek` `@3d` `@2w` `@2026-12-01` set the deadline
- `!low` `!med` `!high` `!urgent` set the priority, `#finance` adds a tag, `~2h` or `~M` sets the estimate
- <kbd>/</kbd> to search, <kbd>Esc</kbd> to close

</td>
</tr>
</table>

<div align="center">
<img src="docs/screenshots/task-detail.png" alt="Task detail panel with status, priority, deadline, start date, time spent, tags and subtasks" width="100%" />
<br /><sub>Every field autosaves. Status, priority, deadline, start date, estimate, timer, tags, subtasks and note live in one calm panel.</sub>
</div>

### 📋 All projects screen (`/p/all`)

The **Open tasks** tile on the Home page links to `/p/all` — even when the count is zero — and opens the shared project screen in **Board** view (the saved view is respected) with **All projects** selected. `/p/all` shows every non-archived task of active projects, including done columns, with the same Board, List, Timeline and Calendar views as a single project. All-projects Board/List/Timeline/Calendar cards show a project badge (icon + name); List groups rows by status/column name across projects (like a project's List) and keeps the project badge on every row. Project-only mutations (New task, Add column, column menus, Archive) are hidden, while filters remain available. Clicking a task opens its real project context in the detail overlay at `/p/all?task=:id` (direct load/refresh supported; done tasks can be opened); Back/close returns to the all-projects screen. Legacy `/tasks/open` and `/tasks/open/:id` URLs redirect to `/p/all` and `/p/all?task=:id`. Each project screen keeps its project-scoped Board · List · Timeline · Calendar views; on narrow screens its header uses compact rows (title, view tabs, search/filter, due filter) and one **More actions** menu for agent/chat/reminders/theme/install/archive.

### 🙈 Hidden fields are presentation, not privacy

Every task detail panel has a small hide control on optional fields and a stable **Hidden** menu that lists what is hidden and restores each entry in its original place: Priority, Deadline, Start, Repeat, Estimate, Time spent, Tags, Description, Subtasks and Note. Title, Status and actions cannot be hidden. Values are never deleted or disabled — a hidden timer keeps running, a repeating task still repeats, a hidden Note stays searchable, and a hidden field keeps its value when restored. Hiding any field applies to **every task in the same project**, not just the task where you clicked it: other tasks in the project hide that field too, including new tasks, generated repeats and tasks moved in from another project. Moving a task to another project uses that project's hidden fields. The preference belongs to the project in SQLite (migrated from older per-task choices), survives archive/restore, and starts empty for a new project. A field with an unsaved edit is saved (or reports a failure and stays visible) before it can be hidden. **Hidden is not privacy or access control:** it only simplifies the panel on every device that opens the same database.

### ⏱️ Estimates and cost, only where you want them

- **Size a task in one tap:** XS (30m) · S (1h) · M (4h) · L (1d) · XL (3d), or type an exact amount like `90m` or `2.5h`.
- **See it against reality:** the panel shows *"3h 10m tracked of ~4h"*, and the card's chip turns amber when you go over.
- **Totals where they help:** column headers show *~9h* of estimated work, project cards show *~32h left*.
- **Cost, if you bill by the hour:** give a project an hourly rate and currency, and estimates and tracked time turn into *~$320 est., $253 so far*. No rate, no money on screen.
- Tasks without an estimate look exactly as before.

### 📝 Notes in Markdown, with diagrams

- Notes are **formatted by default**: headings, lists, tables, code, links. **Click to write**, Esc to finish; it autosaves.
- **Checklists you can tick** right in the formatted note (`- [ ] item`).
- **Mermaid diagrams:** a ` ```mermaid ` block becomes a flowchart, sequence or Gantt diagram, themed to match.
- **Expand** for a roomy side-by-side writer: Markdown on the left, the result on the right.
- Agents' progress logs still read one entry per line, and nothing in a note can run scripts.

### 🏷️ Tags that stay tidy
- Shared by tasks and projects, with suggestions as you type and a stable colour per tag
- Names ignore case, so `Design` and `design` are one tag; unused tags disappear on their own
- **Manage tags** to rename, recolour or delete one everywhere at once

### 📲 Install it, and get reminders

Task Tracker is a **Progressive Web App**: on desktop Chrome/Edge or Android Chrome click **Install** in the top bar for its own window and taskbar/launcher icon; on iPhone and iPad open it in Safari and choose **Share → Add to Home Screen** (the Install button explains the steps). Turn on reminders from the 🔔 bell:

Phones can only install an app (and use push or offline data) from a **secure HTTPS address**. The server listens on localhost by default; for a phone, put it behind a private HTTPS endpoint you control — for example a reverse proxy or VPN with a trusted certificate that forwards `/` and keeps SSE streaming unbuffered (`proxy_buffering off` in nginx) — and keep the API itself on loopback or behind the same access control. There are no accounts: do not expose the API to the public internet.

On phones and tablets the document is pinned to the viewport: page scrolling, pull-to-refresh and rubber-band bounce are disabled while lists, boards, timelines and sheets scroll inside their own panes. The installed app's launch splash and PWA icons use the monochrome Grayscale palette; switching projects keeps the current view non-interactive until the target board arrives and swaps atomically, so no loading placeholder flashes (initial loads use a placeholder matching the active view).

- **Offline data (opt-in, read-only)**: in the 🔔 panel turn on *Offline data* to keep the Home, the all-projects screen (`/api/all/board`), project boards and task details you open on this device (up to 7 days / 20 MB, stored in IndexedDB). Without a connection they open marked as saved and read-only; edits are disabled until you reconnect, and nothing is queued. Turning the switch off or *Clear* removes them. Chat, settings, calendar, proposals and credentials are never saved offline.
- **Updates**: a new version is installed in the background while the app stays usable; use **Reload** in the toast when it suits you.

| Reminder | When | Adjustable |
| --- | --- | --- |
| The day before | at your morning time (default 9:00) | on/off, time |
| The morning it's due | at your morning time | on/off |
| Before a due time | for tasks with a time, e.g. 1 hour before | on/off, 15 min to 1 day |
| When it becomes overdue | at the due time, or the next morning for all-day tasks | on/off |
| Before a calendar block | before meetings and booked task time | on/off, 5 to 30 min |

- **Works with the app closed**: the local server sends reminders through the browser's push service, signed with keys generated on your machine. No account needed.
- **Calm by design**: each reminder fires once, done tasks never remind you, and a burst (say, after your laptop wakes) arrives as one summary.
- **Click a notification** to jump straight to that task.

> Reminders while the app is closed need the Task Tracker server running and an internet connection for the browser's push service. Open windows also receive them over the local live-update stream (a reminder is not shown twice). On iPhone/iPad push reminders require the app to be installed from the Home Screen.

## 🎨 Themes

Thirty-one themes designed for focus. Switch instantly from the brush icon; your choice applies everywhere and is remembered.

| | | |
|:-:|:-:|:-:|
| <img src="docs/screenshots/board-old-money.png" alt="Old Money theme" /><br/>**Old Money** · hunter green & brass | <img src="docs/screenshots/board-midnight.png" alt="Midnight Ink theme" /><br/>**Midnight Ink** · deep navy | <img src="docs/screenshots/board-terminal.png" alt="Terminal theme" /><br/>**Terminal** · neon green on black |
| <img src="docs/screenshots/board-rose-pine.png" alt="Rosé Pine theme" /><br/>**Rosé Pine** · soft rose on midnight | <img src="docs/screenshots/board-sakura.png" alt="Sakura theme" /><br/>**Sakura** · soft blush | <img src="docs/screenshots/board-dracula.png" alt="Dracula theme" /><br/>**Dracula** · purple after dark |
| <img src="docs/screenshots/board-solarized.png" alt="Solarized theme" /><br/>**Solarized** · precise and warm | <img src="docs/screenshots/board-gruvbox.png" alt="Gruvbox theme" /><br/>**Gruvbox** · retro and earthy | <img src="docs/screenshots/board-bubblegum.png" alt="Bubblegum theme" /><br/>**Bubblegum** · playful pink |
| <img src="docs/screenshots/board-grayscale.png" alt="Grayscale theme" /><br/>**Grayscale** · no colour, no glare | <img src="docs/screenshots/board-navy-gold.png" alt="Navy & Gold theme" /><br/>**Navy & Gold** · golden highlights | <img src="docs/screenshots/board-neon-orange.png" alt="Neon Orange theme" /><br/>**Neon Orange** · glowing amber |

Also included: **Catppuccin Latte** and **Mocha** · **Tokyo Night** · **Everforest** and **Everforest Light** · **Nord** · **Kanagawa** · **Paper** · **New York** · **Nordic Frost** · **Sage Garden** · **Espresso Library** · **Graphite** · **Grayscale Dark** · **Crimson** · **Ivy** · **Cardinal** · **Sunset Orange** · **Harbor Gold**

## 🏗️ How it works

```mermaid
flowchart LR
    subgraph clients["&nbsp;👥 Clients&nbsp;"]
        direction TB
        UI["🖥️ <b>React UI</b><br/><small>Board · Timeline · Chat · Voice</small>"]
        AGENT["🤖 <b>AI Agent</b><br/><small>Claude · Cursor · any MCP client</small>"]
    end

    subgraph node["&nbsp;⚙️ Rust binary&nbsp;"]
        direction TB
        API["⚡ <b>Axum API</b><br/><small>tasktracker serve · REST + SSE + web app</small>"]
        CHAT["✨ <b>Assistant</b><br/><small>assistant · actions · voice</small>"]
        MCP["🔌 <b>MCP Server</b><br/><small>tasktracker mcp · 26 tools</small>"]
        CORE["🧠 <b>Shared domain layer</b><br/><small>src/domain · rules &amp; validation</small>"]
        WATCH["👀 <b>Change watcher</b><br/><small>PRAGMA data_version</small>"]
    end

    DB[("🗄️ <b>SQLite · WAL</b><br/><small>~/.tasktracker/tasktracker.db</small>")]
    LLM["🧠 <b>Your LLM</b><br/><small>chat · speech-to-text · voice<br/>OpenAI · Groq · Ollama · LM Studio</small>"]

    UI -->|"HTTP · JSON<br/>optimistic updates"| API
    API -.->|"SSE · live updates"| UI
    AGENT <-->|"stdio · JSON-RPC"| MCP
    API --> CORE
    API --> CHAT
    CHAT --> CORE
    CHAT <-->|"OpenAI-compatible API<br/>streamed"| LLM
    MCP --> CORE
    CORE <-->|"~1 ms queries"| DB
    DB -.->|"writes from<br/>other processes"| WATCH
    WATCH -.->|"broadcast"| API

    classDef client fill:#eef2ff,stroke:#6366f1,stroke-width:2px,color:#1e1b4b
    classDef agent fill:#f5f3ff,stroke:#8b5cf6,stroke-width:2px,color:#2e1065
    classDef server fill:#ecfdf5,stroke:#10b981,stroke-width:2px,color:#064e3b
    classDef core fill:#fff7ed,stroke:#f97316,stroke-width:2.5px,color:#431407
    classDef watch fill:#f0f9ff,stroke:#0ea5e9,stroke-width:1.5px,stroke-dasharray:4 3,color:#082f49
    classDef db fill:#fefce8,stroke:#ca8a04,stroke-width:2.5px,color:#422006
    classDef llm fill:#fdf2f8,stroke:#db2777,stroke-width:2px,stroke-dasharray:5 3,color:#500724

    class UI client
    class AGENT agent
    class API,MCP,CHAT server
    class CORE core
    class WATCH watch
    class DB db
    class LLM llm

    style clients fill:transparent,stroke:#94a3b8,stroke-width:1px,stroke-dasharray:6 4,color:#64748b
    style node fill:transparent,stroke:#94a3b8,stroke-width:1px,stroke-dasharray:6 4,color:#64748b
```

- **One data layer** (`src/domain`) holds every business rule, shared by the API, the assistant and the MCP server, so humans and agents always behave the same way. The HTTP server (`tasktracker serve`) and the MCP server (`tasktracker mcp`) are two modes of the same Rust binary and need no Node runtime.
- **Grounded chat without tool calling:** the server sends the model a compact, budgeted snapshot of your board, and the model proposes changes as a small structured block that the app validates and shows for approval. It works even with small local models. Your API key never reaches the browser.
- **Live sync without polling the API:** the server watches SQLite's `PRAGMA data_version` and pushes changes from other processes to browsers over Server-Sent Events.
- **WAL mode** lets the web app and an agent write at the same time.
- **Optimistic UI** with fractional ordering means drag & drop, on the board or the timeline, never waits on the server.

<details>
<summary><b>✨ Ask: from your question to an answer, and changes you approve</b></summary>

```mermaid
sequenceDiagram
    autonumber
    actor You
    participant UI as 🖥️ Browser
    participant API as ⚡ Fastify API
    participant DB as 🗄️ SQLite
    participant LLM as 🧠 Your LLM

    You->>UI: "What should I focus on today?" (typed or spoken)
    UI->>API: POST /api/chat (conversation + open project)
    API->>DB: active projects, columns, tasks
    API->>API: build a compact snapshot<br/>(local dates, due labels, priorities, tags)
    API->>LLM: system prompt + snapshot + conversation<br/>(your key is added here, server-side)
    LLM-->>API: streamed tokens
    API-->>UI: streamed text
    Note over UI: Answer appears word by word ✨<br/>and can be read aloud 🔊
    opt the answer proposes changes
        UI->>API: preview the proposed changes
        API-->>UI: plain-language list, checked against the board's rules
        UI->>You: approval card: tick what you want
        You->>UI: Apply
        UI->>API: apply the approved changes
        API->>DB: one transaction, all or nothing
        API-)UI: board updates live
    end
```

</details>

<details>
<summary><b>⚡ Live sync: an agent's change appears on your board</b></summary>

```mermaid
sequenceDiagram
    autonumber
    participant AI as 🤖 AI Agent
    participant MCP as 🔌 MCP Server
    participant DB as 🗄️ SQLite
    participant API as ⚡ Fastify API
    participant UI as 🖥️ Browser

    AI->>MCP: complete_task(id: 12, note: "Shipped ✅")
    alt Ask me first (default)
        MCP->>DB: save a request for your approval
        MCP-->>AI: waiting for approval (request 7)
        Note over DB: You tap Apply in the inbox
        DB->>DB: append note + move to Done (one transaction)
    else Apply right away
        MCP->>DB: append note + move to Done (one transaction)
        MCP-->>AI: ✓ Completed task 12 → Done
    end
    loop every 500 ms
        API->>DB: PRAGMA data_version
    end
    DB-->>API: version changed
    API-)UI: SSE event: change
    UI->>API: GET /api/board
    API-->>UI: full board (~1 ms)
    Note over UI: Card glides into Done ✨<br/>no refresh needed
```

</details>

<details>
<summary><b>🔔 Reminders: from a deadline to your screen</b></summary>

```mermaid
sequenceDiagram
    autonumber
    participant REM as ⏰ Reminder engine
    participant DB as 🗄️ SQLite
    participant PUSH as ☁️ Browser push service
    participant SW as 🔔 Service worker
    actor You

    loop every minute
        REM->>DB: open tasks with deadlines
    end
    REM->>REM: due and not yet sent?
    REM->>DB: log it (each reminder fires once)
    REM->>PUSH: Web Push, signed with local VAPID keys
    PUSH->>SW: deliver, even if the app is closed
    SW->>You: "Due in 30 min · Send proposal"
    You->>SW: click
    SW-->>You: opens that task
```

</details>

| Layer | Tech |
| --- | --- |
| Frontend | React 19 · Vite · Tailwind CSS v4 · Radix UI · dnd-kit · Zustand · Sonner |
| Backend | Rust · Axum · Tokio · `rusqlite` (bundled SQLite) · `reqwest` · Web Push (VAPID) |
| AI | Any OpenAI-compatible API: `/chat/completions` (streaming), `/audio/transcriptions`, `/audio/speech` · MCP over stdio (`tasktracker mcp`) |
| App | Web App Manifest · versioned Service Worker precache · Push & Notifications · opt-in read-only offline snapshots · MediaRecorder & Web Speech |

<details>
<summary><b>Configuration</b></summary>

| Env var | Default | |
| --- | --- | --- |
| `PORT` | `1717` | Web server port |
| `HOST` | `127.0.0.1` | Bound to localhost only by default |
| `TASKTRACKER_DB` | `~/.tasktracker/tasktracker.db` | Shared by the web app and the MCP server |
| `TASKTRACKER_DIST` | `web/dist` beside the binary/repo | Built UI directory served by `tasktracker serve` |

**Backup and restore** (stop the server and any MCP session first, or use SQLite's backup API):
```bash
sqlite3 ~/.tasktracker/tasktracker.db ".backup tasktracker-backup.db"
# restore: keep a copy of the current file, stop all writers, then
rm -f ~/.tasktracker/tasktracker.db-wal ~/.tasktracker/tasktracker.db-shm
cp tasktracker-backup.db ~/.tasktracker/tasktracker.db
```
Before upgrading from an older Node backend, back up the database; the Rust server upgrades the schema in place and never downgrades a database written by a newer version.

**Rollback:** stop every writer (the HTTP server and any MCP sessions), preserve a copy of the current database, and keep the previous binary, matching `web/dist` assets and environment configuration until smoke checks pass. If no post-cutover writes need keeping, restore the pre-cutover backup together with the matching prior binary and assets — never downgrade a live database in place. If writes happened after the cutover, export or reconcile them explicitly before restoring. Installed PWAs are real clients: keep the same origin so the manifest identity and push subscriptions survive, and deploy the matching worker/assets so its versioned cache is replaced without deleting unrelated origin caches. Do not run two reminder workers against one database.

The AI provider (and optional voice models) is configured in the app (✨ → settings) and stored in the same database.

</details>

<details>
<summary><b>REST API</b></summary>

| Method | Endpoint | |
| --- | --- | --- |
| `GET` | `/api/home` | Every project with stats, tasks due soon, and all tags |
| `GET` / `POST` | `/api/projects` | List or create projects |
| `GET` | `/api/projects/:id/board` | A project's columns and active tasks, with subtasks and tags |
| `PATCH` / `DELETE` | `/api/projects/:id` | Edit (incl. priority and tags), archive or delete a project |
| `POST` | `/api/projects/:id/move` | `{ index }` to reorder |
| `GET` | `/api/timeline` | Active projects with their dated tasks, for the home-page timeline |
| `GET` | `/api/all/board` | Every active project with its columns, non-archived tasks (with `projectId`) and tags, for `/p/all` |
| `GET` | `/api/tasks/open?cursor=&limit=` | Legacy grouped open-task page API (`{ groups, nextCursor }`; default 50, max 200 per page) |
| `GET` | `/api/tasks/:id/context` | `{ task, project, columns }` for any non-archived task (404 when archived/missing), for the `/p/all` detail overlay |
| `GET` | `/api/tasks/:id/detail` | Legacy `{ task, project, columns }` for an open task (404 when not open) |
| `PATCH` | `/api/tasks/:id/field-visibility` | `{ field, hidden }` hides/restores one detail field for every task in the task's project (`hiddenFields` in task payloads) |
| `GET` | `/api/tasks?project=&q=&tag=&column=&overdue=&dueWithinDays=&archived=` | Search and filter |
| `POST` | `/api/tasks` | Create |
| `PATCH` | `/api/tasks/:id` | Update fields (incl. `startAt`, `dueAt`, `tags`), archive or restore |
| `POST` | `/api/tasks/:id/move` | `{ columnId, index }` |
| `POST` | `/api/tasks/:id/complete` | Move to the done column |
| `POST` | `/api/tasks/:id/timer/start` · `/stop` | Time tracking |
| `POST` | `/api/tasks/:id/subtasks` | Add a subtask |
| `PATCH` / `DELETE` | `/api/subtasks/:id` | Update or delete a subtask |
| `POST` / `PATCH` / `DELETE` | `/api/columns[/:id]` | Manage columns (`POST { projectId, … }`, `DELETE ?moveTo=<id>`) |
| `GET` | `/api/tags` | Every tag with its colour and usage counts |
| `PATCH` / `DELETE` | `/api/tags/:id` | Rename or recolour a tag everywhere, or delete it |
| `GET` / `PATCH` | `/api/settings/reminders` | Reminder preferences |
| `GET` | `/api/push/key` | Public VAPID key for subscribing |
| `POST` | `/api/push/subscribe` · `/unsubscribe` | Register or remove a browser for push |
| `POST` | `/api/push/test` | Send a test notification |
| `GET` / `PATCH` | `/api/settings/llm` | AI provider (base URL, model, key, voice models). The key is write-only |
| `GET` | `/api/chat/models` | Models offered by the provider (also a connection test) |
| `POST` | `/api/chat` | `{ messages, projectId }`, streams the reply as plain text |
| `POST` | `/api/chat/actions/preview` · `/apply` | Check, then apply, changes the assistant proposed |
| `GET` | `/api/proposals?status=pending\|recent` | Change requests from agents |
| `POST` | `/api/proposals/:id/apply` · `/dismiss` | Approve (optionally `{ selected }`) or dismiss a request |
| `GET` / `PATCH` | `/api/settings/agents` | `{ approval: "ask" \| "auto" }` |
| `POST` | `/api/chat/transcribe` | Raw audio body → `{ text }` |
| `POST` | `/api/chat/speech` | `{ text }` → audio |
| `GET` | `/api/events` | Server-Sent Events stream (`change`, `reminder`) |

</details>

## 🧭 Roadmap

Task Tracker is young and moving fast. Here's where it's heading, and **every item is open for contributors**. Comment on an issue (or open one) to claim it.

### ✅ Recently shipped
- 📅 **Calendar**: working hours, meetings, time off and booked task time, with *Plan my week* and the assistant fitting tasks into free time
- 🔁 **Repeating tasks**: daily to yearly, with the next one added when you finish
- 📦 **Move tasks between projects**, from the task panel or by an agent
- ↕️ **Sort the home page by priority**, drag-to-reorder subtasks, and **hold Space to talk**
- 🎨 **Seven new themes**: Catppuccin Latte & Mocha, Tokyo Night, Everforest (dark & light), Nord and Kanagawa
- ⏱️ **Estimates and cost**: XS–XL sizes or exact amounts, over-estimate hints, per-project hourly rate
- 📝 **Markdown notes** with tickable checklists and Mermaid diagrams
- 🤝 **Multi-agent safety**: "working on it" claims that expire on their own, and warnings for changes made since an agent asked
- ✋ **Agents ask first**: MCP changes wait in an approval inbox (or apply right away, your choice)
- 🎙️ **Voice**: talk to the assistant and hear it answer, hands-free
- ✅ **Assistant actions** with an approval card for every change, and plain-language errors
- 🗓️ **Timeline (Gantt)** per project and across projects, with drag to reschedule and optional start dates
- 🏷️ **Tags** on tasks and projects, and **project priority**
- ✨ **AI chat** with any OpenAI-compatible provider, grounded in your board
- 🗂️ Multiple projects with a home page, drag-to-reorder projects and columns
- 📲 Installable app with deadline reminders that work while it's closed
- 🎨 Thirty-one themes

### 🤖 AI and agents

| Idea | What it means | Status |
| --- | --- | --- |
| **Planning agent** | Watches your timeline and proactively proposes fixes: spread out a crowded week, move what's slipping, break big goals into tasks. Every change still goes through the approval card | 🧪 Designing |
| **Daily briefing** | A morning note, spoken or written: what's due, what's at risk, and a suggested plan for the day | 📋 Planned |
| **Weekly review** | What you finished, what slipped, and where your time went, from the timer data | 📋 Planned |
| **Undo for applied changes** | One click to roll back everything the assistant just applied | 🙋 Help wanted |
| **Native tool calling** | Use the provider's function calling when available, with the approval card as the fallback | 🙋 Help wanted |
| **Natural-language capture** | "Remind me to renew insurance next Friday, high priority, #bills" → a fully filled task | 🙋 Help wanted |
| **Risk radar** | Flags tasks likely to slip, from deadlines, subtask progress and how long similar tasks took | 🧪 Exploring |
| **Semantic search** | Find tasks by meaning, with local embeddings, so it works offline | 🧪 Exploring |
| **Remote MCP** | Streamable-HTTP transport, so agents on other machines can connect | 🙋 Help wanted |

### 📋 Planning and productivity

| Idea | Status |
| --- | --- |
| 🎯 **Goals**: link tasks to longer-term goals and track progress toward them | 📋 Planned |
| 🔗 **Task dependencies**: "blocked by #12", drawn as links on the timeline | 🧪 Exploring |
| 🔁 **Custom repeats**: "every 3 days", "every Mon and Thu", or ending after N times | 🙋 Help wanted |
| 💾 **Saved filters**: a tag + deadline + search combination one click away | 🙋 Help wanted |
| 🍅 **Focus mode**: one task, a Pomodoro timer, everything else hidden | 🙋 Help wanted |
| 📄 **Task templates** for repeatable checklists | 🙋 Help wanted |

### 🔄 Data and platforms

| Idea | Status |
| --- | --- |
| 📥 **Import** from Trello, Todoist and GitHub Issues | 🙋 Help wanted |
| 📤 **Export** a board as Markdown or JSON, and one-click backups | 🙋 Help wanted |
| 📱 **Phone access** on your local network with HTTPS, so phones can install the app | 🧪 Exploring |
| 🔄 **Optional sync** between your own devices, still with no cloud account | 🧪 Exploring |
| ⌨️ **Command palette** (<kbd>⌘K</kbd>) and a keyboard shortcuts sheet (<kbd>?</kbd>) | 🙋 Help wanted |
| 🌍 **Translations** and an accessibility audit | 🙋 Help wanted |

<sub>🧪 Exploring: open design question · 📋 Planned: agreed direction · 🙋 Help wanted: ready to pick up</sub>

## 🛠️ Development

```bash
npm run dev              # Rust API on :1717 + Vite with hot reload on :5173
npm test                 # cargo test: migrations, domain, REST matrix, SSE/watch, reminders, MCP, UI data endpoints
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
npm run build            # production build of the UI (writes web/dist + sw-precache.json)
```

The Rust entry point has two subcommands: `tasktracker serve` (HTTP API, SSE, reminders, built UI) and `tasktracker mcp` (stdio MCP server, no web server needed). `cargo run --locked -- serve` and `cargo run --locked --release -- serve` work for development and release builds; `npm start` and `npm run mcp` wrap them.

## 🤝 Contributing

**Contributions of every size are welcome**, from fixing a typo to adding a theme or building the planning agent. If this is your first open-source contribution, even better: we'd love to help you land it.

1. Read the **[Contributing Guide](CONTRIBUTING.md)**. It takes about 3 minutes.
2. Pick something from the [roadmap](#-roadmap), look for issues labelled [`good first issue`](https://github.com/Parv17k/tasktracker/labels/good%20first%20issue), or browse the [ideas list](CONTRIBUTING.md#-ideas-to-get-you-started).
3. Fork, branch, code, and open a pull request.

Not sure where to start? [Open an issue](https://github.com/Parv17k/tasktracker/issues/new/choose) and say hi. 👋

Please be kind, be patient, and assume good intent.

## ⭐ Support

If Task Tracker helps you stay focused, consider **starring the repo**. It helps others find it.

## License

[MIT](LICENSE) © Parv Khatri
