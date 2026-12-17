# Handoff — rust-axum-mobile-task-experience

## State

- 10/31 tasks checked in `tasks.md` (1.1–2.6 + 4.1). Most remaining code was already present in commit `2d58ac7`, including tasks 3.x, 4.2–4.4, 5.x, 6.x, 7.1–7.2 drafts.
- No commit made for this session's changes; see `git status` below.

## Environment

- Rust toolchain 1.100.1 is installed in **WSL Ubuntu** (`/home/serhii/.cargo/bin/cargo`). Windows Rust install exists in `C:\Users\Serhii\.cargo\bin` but cannot link (no MSVC linker; Git `link.exe` shadows it). Use WSL:
  ```bash
  wsl -e bash -lc 'cd /mnt/c/Users/Serhii/Projects/personal/tasktracker && source ~/.cargo/env && CARGO_TARGET_DIR=/home/serhii/tt-target cargo test --locked'
  ```
- `npm ci` completed (node_modules present, 360 packages); `npm run build` succeeds and writes `web/dist/sw-precache.json`.
- Playwright browser binaries exist under `C:\Users\Serhii\AppData\Local\ms-playwright` (chromium-1255); no Playwright npm package installed yet.

## Verified so far

- Full Rust test suite passed before this session's edits (`cargo test --locked` — all 35 integration tests across 12 files). `assistant_context` initially failed due CRLF in `src/assistant/system_prompt.txt`; fixed by `.replace("\r\n", "\n")` in `src/assistant.rs`.
- `npm run build` succeeds (warning: large chunks >800 kB, pre-existing).
- `cargo fmt --all -- --check` fails in existing tests (`tests/assistant.rs`, `tests/protocol.rs`, `tests/push_support/mod.rs`); needs `cargo fmt --all` after edits.
- `cargo clippy --locked --all-targets -- -D warnings` fails on `tests/protocol.rs:141` unused `Result` from `other.run(...)`; needs handling/`let _ =`.
- `tests/protocol.rs:141` calls `other.run(...)` returning `Result<Result<...>>`; must use result.

## Changes made this session (uncommitted)

### Backend
- `src/assistant.rs`: strip CRLF from included `system_prompt.txt` before substitutions (fixes Windows/golden test).
- `src/mcp/tools.rs`: **implemented `get_calendar`** — it was a stub returning `fail("PENDING-assistant-calendar-context")`. Now calls `crate::assistant::calendar_context(&self.conn, Utc::now(), days)` with schema-bounded days (default 7). Needs test coverage.

### Frontend
- `Home.jsx`: added responsive header (`useIsDesktop`, `md` = 768px). Desktop keeps existing header. Narrow (<768px) shows logo/title + compact labelled **Menu** (unread badge on trigger and in Agent requests item) + direct **New project** primary button. Menu items: Agent requests, Chat, Reminders, Theme, conditional Install (native `promptInstall` or manual-instructions Sheet), Calendar. Mobile surfaces mounted once: `AgentInboxSheet`, `RemindersPanel` in `Sheet`, `ThemeGrid` in `Sheet`, install help in `Sheet`.
- `AgentInbox.jsx`: extracted exported controlled `AgentInboxSheet`; moved proposal toast listener into it so desktop button and mobile sheet both announce; `AgentInboxButton` wraps it.
- `Reminders.jsx`: extracted exported `RemindersPanel` (hooks/state moved inside); `RemindersButton` now only owns Popover + trigger icon and renders `<RemindersPanel onInfo={setInfo}/>` when open.
- `TopBar.jsx`: extracted exported `ThemeGrid`; `ThemePicker` uses it.
- `ui.jsx`: Dialog `max-h-[calc(100dvh-2rem)] overflow-y-auto`; Sheet uses safe-area top/bottom inline styles, `maxHeight: 100dvh`, and left/right safe-area padding.
- `styles.css`: `100dvh` via `@supports`; `#root` pads top/right/bottom/left with `env(safe-area-inset-*)`.
- `fieldSync.js`: remembers last failed save per field until a later successful save, so `flush(field)` rejects if the pending edit failed before hide was clicked.
- `Note.jsx`: `NoteField` now calls `useFlushRegistration('note', flush)` so hiding Note flushes an unsaved Markdown edit.
- `offline.js`: fixed bug where authoritative 404/401/403 set `offline = true`; now purges snapshot and clears offline state. Any non-connectivity HTTP answer marks online.
- `OpenTasks.jsx`:
  - Refresh resets `loadingMore`, resets error state properly, expands `loadExtent` maxPages for >600 loaded cards.
  - Offline partial list: if page 1+ loaded from snapshots and a later page has no snapshot/is offline, returns loaded partial pages instead of failing the whole list.
  - Added pending field/visibility refs + `applyServerTask` using `mergeServerTask`/`withHidden` so full-task responses (update/visibility) don't overwrite unrelated in-flight local edits; visibility failure restores only that field.
  - Uses `useOfflineState` once for readOnly.

### Not yet done / next steps
1. **Fix `tests/protocol.rs:141` must-use** and run `cargo fmt --all` (formatting is currently failing).
2. **Run full Rust tests + clippy** after edits, especially new `get_calendar` and offline/OpenTasks changes compile (frontend build too).
3. **Add missing backend tests required by task text**:
   - 3.1: missing credentials, provider reachability/error codes, split SSE chunks across network chunks, first chunk before upstream completes, client disconnect cancels upstream, key scrubbing.
   - 3.2: malformed/empty MIME, oversize audio, supported audio types, provider failures, exact binary speech body.
   - 3.3: two clients distinct IDs, reconnect, failed transaction, external writer during HTTP write.
   - 3.4: 404/410 subscription cleanup vs transient push error, SSE + test payload/link, VAPID header (`push_support::verify_vapid` currently unused), legacy stored key/subscription format.
   - 3.5: MCP call cases for reads/approvals/auto-write/plan/block/claims cleanup; existing `tests/protocol.rs` only initializes/lists/get_board; `test/characterization/golden/mcp.json` (139 steps) is currently unreplayed. Also verify `get_calendar` result.
   - 3.6: confirm all families/goldens covered; note `golden/mcp.json` is date-sensitive (recorded 2026-12-17: seed dates show "Due today / Dec 24"); avoid or normalize relative dates if adding replay.
4. **Frontend verification** with Playwright/Chromium:
   - widths 320/360/390/768/desktop: no header overflow, Menu + New project fit, badge visible, each action opens one surface, focus restoration.
   - Open tasks: Home tile link (zero/nonzero), grouped order, detail from project B shows B columns, direct deep link + refresh, Back/Forward, close returns to list/scroll/focus, local + SSE/MCP reconciliation, pagination >50, delayed stale responses.
   - Hidden fields: hide/restore two fields, order preserved, reload/other client, pending description/note edit during hide, failure retry, board + Open tasks entry points, offline read-only.
   - PWA: manifest/icons MIME, SW versioned precache/offline deep link, old `tt-shell-v1` cleanup, unrelated cache kept, update toast does not auto-reload, offline snapshots opt-in/off/clear/404 purge, partial open list, push states (denied/install-required/insecure/offline/error), notification target validation.
   - Task 6.2 safe-area/dynamic-height now added; verify visually/emulation.
5. **Docs (task 7.2)**:
   - `CONTRIBUTING.md` still says Node 22.13 is "the only requirement" — add Rust 1.100.1/MSRV (`rust-toolchain.toml`), `cargo build`, MCP command.
   - README has Rust commands/REST rows/open tasks? Needs explicit mention of Open tasks screen, **Hidden** field meaning (presentation only, not privacy), rollback steps (restore backup + matching binary/assets, stop writers, never downgrade live DB), MSRV/Rust requirement, mobile HTTPS deploy already mostly there.
   - `CHANGELOG.md` Unreleased lacks Rust cutover, Open tasks, Hidden fields, responsive header, PWA/precache/offline/push/install items — add user-facing release notes.
   - `.gitignore` already has `node_modules`, `target`, `web/dist`, `*.db*`; legacy `server/`, `mcp/`, `test/*.test.js` are already deleted in HEAD (only `test/characterization/*` remains). Verify `package-lock.json` matches package.json (task 7.1) and runtime without Node on PATH.
6. **Task 7.3 checks** after last edits: WSL `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`, targeted/all cargo tests, `npm run build`, Playwright specs; record commands/results.
7. **Task 7.4** real device acceptance (desktop Chromium/Android Chrome/iOS Safari Home Screen) not available; leave unchecked with explicit missing-hardware note; do not mark green from emulation.
8. **Task 7.5** update `tasks.md` checkboxes for verified tasks only; run `openspec validate rust-axum-mobile-task-experience --strict`; leave change unarchived.

## Important existing code facts
- Rust binary: `tasktracker serve|mcp`, default DB `~/.tasktracker/tasktracker.db`, `HOST` loopback, `PORT 1717`, `TASKTRACKER_DIST`.
- Open API routes already exist: `/api/tasks/open`, `/api/tasks/:id/detail`, `/api/tasks/:id/field-visibility`; schema v12 `task_hidden_fields`; `hiddenFields` in task DTO.
- Existing tests pass with `TZ=Europe/Kyiv` (set in relevant tests); `tests/rest_matrix.rs` compares full legacy baseline rows and ignores `task_hidden_fields`/`settings`.
- `mcp` catalog is `src/mcp/tools.json` (26 tools); `src/mcp.rs` protocol newline-delimited JSON-RPC; `Server::handle_line/release_all` public, `Tools` methods private.
- Service worker `web/public/sw.js` + Vite plugin writes `web/dist/sw-precache.json` (`{version, files}`), caches only `tt-shell-*`.
