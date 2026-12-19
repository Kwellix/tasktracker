# Changelog

## Unreleased

- 🎴 **All-projects board cards:** on `/p/all` the Board uses 500px cards on desktop and full-width-minus-padding cards on phones. The priority icon sits before the task title, the project badge moves to the top-right corner (long titles wrap underneath it), and the archive button moves to the bottom-right, while the remaining metadata icons stay in the bottom row.
- 🦀 **Rust backend:** the HTTP API, live updates, reminders/Web Push and MCP server now run from one `tasktracker` binary (`tasktracker serve` / `tasktracker mcp`) with SQLite bundled — no Node runtime in production. Existing `~/.tasktracker/tasktracker.db` files are upgraded in place, preserving settings, VAPID keys and push subscriptions. `npm start` / `npm run mcp` wrap the Rust binary.
- 🗓️ **Due-within-days filters:** date-only deadlines now compare against whole local calendar days, so `due_within_days` includes the local Nth day consistently at any hour/timezone (timed deadlines keep the exact 24-hour cutoff).
- 🎨 **Project icons and dialog:** type any emoji (up to 32 characters) or attach an image link in the project dialog. The Rust service downloads PNG, JPEG, GIF or WebP images up to 2 MB, stores them in SQLite (schema v14), exposes a versioned `iconImage` URL at `/api/projects/:id/icon`, and shows the image in project headers, switchers, project cards, board/list/timeline/calendar badges and task menus. Replacing an image overwrites the project's single stored row and changes the URL version; choosing an emoji (including via the edit dialog, REST or MCP icon change) deletes the old stored image and returns to the emoji. **Priority**, **Tags** and **Hourly rate** sections in the create/edit dialog start collapsed with current-value summaries. Project card **⋯** actions stay visible on touch/mobile and reveal on hover/focus on desktop.
- 🗂️ **All projects screen at `/p/all`:** the standalone `/tasks/open` page is gone. The Home **Open tasks** tile and the project switcher's **All projects** entry open `/p/all` in the shared project screen with all four views — **Board · List · Timeline · Calendar** — and filters. Every card/row in all-projects mode shows a small project badge (icon + name), and the all-projects **Board and List** group by status across projects (merging same-named columns into one board column / list section; unique statuses keep their own). Dragging a card into a merged board column moves it to the matching status in the task's own project (or leaves it unchanged if that status is absent there). Project-only controls (New task, Add column, column menus, Archive) are hidden. Details open over the screen at `/p/all?task=:id` with the task's real project context (done tasks open too). Legacy `/tasks/open` and `/tasks/open/:id` links redirect to `/p/all` and `/p/all?task=:id`. Each project's own Board · List · Timeline · Calendar views stay unchanged.
- 🙈 **Hidden fields (project-wide):** hide optional fields (Priority, Deadline, Start, Repeat, Estimate, Time spent, Tags, Description, Subtasks, Note) from a task's detail panel; the choice applies to every task in that project, including new/repeated/moved-in tasks, and can be restored per field from **Hidden** in original order. Values, timers, repeats and search stay intact; pending edits are saved before hiding. Existing per-task choices are folded into their project on upgrade. Presentation only — not privacy or a permission.
- 📋 **Project List view:** the **List** tab alongside Board, Timeline and Calendar stays project-scoped by default (grouped by column, with search/tag/due filters, hidden columns excluded, and shared task-panel opening); the same List is available in all-projects mode for `/p/all`.
- 🏠 **Home order and collapse:** the **Coming up** strip is back above the Projects block and can be collapsed/expanded, with the choice remembered on the device. Its “Next 7 days, every project” caption is hidden on phones and stays visible on desktop.
- 🧭 **Header refinement:** project and all-projects headings wrap instead of truncating, the title/status block keeps a 350px minimum on wide desktops, the four-view switcher is centered on desktop, and secondary project actions (Agent requests, Chat, Reminders, Theme, Install and Archived tasks) move into a compact **More actions** menu whose height matches neighboring controls. Search, due/tag filters, **More actions** and **New task** stay on one line at 1280px+ (with New task grouped to the menu if narrower desktop rows wrap), and DueFilter/TopBar spacing are tightened to fit. Desktop Home also moves Calendar and the four utility actions into **Menu** beside **New project**; Menu and New project have the same phone height.
- 📱 **Responsive Home header:** narrow screens keep the logo/title and primary **New project** action and move Calendar, Agent requests (with unread badge), assistant, reminders, theme and conditional Install into one labelled **Menu**; dialogs and sheets use safe-area padding and dynamic viewport height.
- 📱 **Mobile project header:** on narrow screens the project/all-projects header is rebuilt as clean rows: home/title/stats + compact New task and **More actions** menu (Agent requests, Chat, Reminders, Theme, Install, Archived), a full-width four-tab view switcher, search with tag/hidden filters, and a single-line due filter. The menu opens the same sheets/panels as desktop instead of scattering icons over wrapped rows.
- 🧷 **Mobile scroll lock and PWA icons:** on phones/tablets the document is pinned to the visual viewport (`position: fixed`, `overflow: hidden`, `overscroll-behavior: none`) so pull-to-refresh and bounce cannot move the page, while lists, boards, timelines and sheets keep their own inner scroll. The square `apple-touch-icon.png` and `maskable-512.png` icons were rounded to the same 15/64 radius as the favicon and header logo, and the PWA icon set plus launch splash now use monochrome grayscale palette colors (`#e6e6e6` background, `#262626` theme color).
- 🔄 **No view flash when switching projects:** a project-to-project switch keeps the current Board, List, Timeline or Calendar on screen and non-interactive until the target board arrives, then swaps atomically — no Kanban/list loading placeholder flashes. Initial loads (direct URL/Home) still show a placeholder matching the active view (List, Timeline, Calendar or Board).
- 📲 **PWA, offline data and install:** versioned service-worker precache tied to each build, controlled updates (a new build waits until you choose **Reload**, even with a draft open), cleanup of old `tt-shell-v1` caches without touching other origin caches, and missing assets never return HTML. Install handles Chromium's native prompt, iOS/iPadOS Share → Add to Home Screen and Safari's Add to Dock, explains insecure LAN HTTP, and keeps working when service workers are blocked. Opt-in read-only offline snapshots save Home, the all-projects screen (`/api/all/board`), task contexts, visited boards and task details (7 days / 20 MB IndexedDB), never credentials/chat/calendar/proposals, show a clear offline state, and purge on server denial or Clear.
- 🔔 **Reminders and push:** Web Push sends decrypted-compatible `aes128gcm` messages signed with the stored VAPID keys; expired/revoked subscriptions (404/410) are cleaned up while transient failures are kept, each reminder fires once across restarts, and bursts become one summary. Open tabs still get SSE reminders without duplicate notifications.
- 🔄 **Live updates:** SSE announces committed writes from this tab, another tab or an MCP process without dropping concurrent external commits; rolled-back/no-op writes stay quiet and slow clients get a full refresh.
- 🤖 **MCP:** all 26 tools, approval queue, apply-right-away mode, claims/leases and session cleanup work over stdio with no web server, and MCP writes refresh open browsers.

- 📅 **Calendar:** day, week and month views of your time, for every project (home page → Calendar) or one (a board's Calendar view). Set **working hours** per day with breaks; **block time** for meetings and appointments by dragging, add **time off**, and drag tasks from *To plan* to **book time** for them. Blocks repeat, and one event of a series can be moved, renamed or removed on its own.
- 📊 **What fits:** each day shows its free time, and flags when more estimated work is due by then than there's time for.
- ✨ **Plan my week:** fits what's left of your tasks' estimates into free working time, most important first and before deadlines, in sessions of up to 2h (adjustable). Review the dashed plan, leave sessions out, then book it.
- 🤖 **The assistant and agents plan too:** ask *"fit my high-priority tasks into my free time this week"* and each suggested session appears on the approval card. Five new MCP tools: `get_calendar`, `plan_time`, `block_time`, `update_block`, `delete_block`.
- 🔔 Reminders shortly before meetings and booked task time.
- ⏱️ **Estimates:** size tasks XS–XL (30m to 3d) or set an exact amount; see tracked time against it, with an amber hint when over. Totals on column headers and project cards. Quick add: `~2h`, `~M`.
- 💰 **Cost:** an optional hourly rate and currency per project turns estimates and tracked time into cost. Hidden unless a rate is set.
- 📝 **Markdown notes:** formatted by default, click to write, tickable checklists, tables and code, ` ```mermaid ` diagrams, and an expanded side-by-side writer.
- 🤝 **When two agents touch the same card:** agents can mark a card as being worked on (`claim_task` / `release_task`). Claims are leases, not locks: they expire after 30 minutes without activity, clear when the agent disconnects or the card is done, and you can release one anytime.
- ⚠️ **No stale overwrites:** requests remember the values they'd replace; changes made since the agent asked are flagged and start unticked.
- Side panels now close with a single Esc (the close button's tooltip no longer pops up on open).
- 🔁 **Repeating tasks:** every day, weekday, week, 2 weeks, month or year. Finishing one adds the next with its deadline (and start) moved on, never already overdue, with fresh subtasks. Undo takes the new one back. Agents and chat can set `repeat` too.
- 📦 **Move tasks between projects** from the task panel's ⋯ menu; the task keeps its status when the other project has a column with the same name. Agents and chat can pass `project` to `move_task`.
- ↕️ **Sort the home page by priority** (urgent first), or keep your own drag order.
- Drag subtasks by their grip to reorder them.
- 🎙️ **Push-to-talk:** in chat, hold Space to speak and let go to send.
- 🎨 **Seven new themes:** Catppuccin Latte and Mocha, Tokyo Night, Everforest and Everforest Light, Nord and Kanagawa (31 in all). Colours follow the originals, adjusted where needed so text stays readable.

## v1.0.0 · 2026-10-04

The first stable release: a local-first task board for you and your AI agents.

### 🤖 Work with AI agents
- **MCP server with 19 tools** so Claude Code, Cursor and other agents can plan, update and complete tasks.
- **Agents ask first** (default): their changes wait in the 🤖 Agent requests inbox, in plain words, until you approve. Switch to *Apply right away* when you trust an agent. Agents can check the outcome with `get_request`.

### ✨ Built-in assistant
- Chat with any OpenAI-compatible provider (OpenAI, OpenRouter, Groq, Ollama, LM Studio), grounded in a snapshot of your board.
- **Proposes, you approve**: changes appear on an approval card, are checked against the board's rules, and apply all-or-nothing. It can't delete anything.
- **Voice**: speak your question, hear the answer, hands-free. Uses your provider's speech models or the browser's.
- Plain-language errors when the provider is down, the key is wrong or the URL is off.

### 🗓️ Planning
- **Timeline (Gantt)** per project and across all projects, with drag to reschedule and optional start dates.
- Projects with a home page, **priorities** and **tags**; colour tags on tasks; deadlines that read like a person wrote them.
- Quick add: `Send invoice @fri !high #finance`.

### 🧘 Everyday
- Installable app (PWA) with deadline reminders that work while it's closed.
- Twenty-four focus-friendly themes.
- One SQLite file on your machine. No account, no cloud, no telemetry.
