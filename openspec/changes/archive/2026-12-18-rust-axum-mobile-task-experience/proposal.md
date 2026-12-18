## Why

Task Tracker’s backend, reminder delivery, and MCP tooling currently share a Node.js data layer; replacing it must preserve both stored data and existing workflows. On mobile the dashboard header overflows and the existing web app does not provide a usable install path across platforms. The dashboard also counts open tasks without offering a cross-project list, and every task detail field is always visible.

## What Changes

- Replace Fastify and the Node.js data layer, reminder scheduler, assistant backend, and MCP runtime with Rust. Axum serves the React app and HTTP API; an MCP stdio command shares the Rust domain layer and the existing SQLite file. Keep existing data, wire contracts, and localhost defaults.
- **BREAKING (operator command only):** direct invocations of `node server/index.js` and `node mcp/index.js` move to the Rust commands. Preserve the `npm start`, `npm run dev`, and `npm run mcp` entry points by pointing them to Rust; Node remains a frontend build dependency, not a production backend dependency.
- Make the PWA installable and usable in standalone mode on Android Chromium and on iOS/iPadOS Safari as well as desktop. Deliver safe updates, an offline shell and opt-in read-only offline viewing of recent task data; retain deadline notifications on supported platforms. Document secure mobile access to the local server without exposing its unauthenticated API publicly.
- Make all Home header actions reachable without horizontal page overflow at mobile widths, including when Install and unread agent requests are visible.
- Replace the standalone **Open tasks** screen with an **All projects** mode of the project screen at `/p/all`: open it from the Home **Open tasks** tile and the project switcher, keep all four views (Board, List, Timeline, Calendar) and filters, show a project badge on every card/row, hide project-only mutations, and open shared task details at `/p/all?task=:id`. Legacy `/tasks/open` URLs redirect to `/p/all`.
- Let users hide optional fields from a task’s detail view and restore them individually through **Hidden**. Save visibility per project so the choice applies to every task in that project without changing the field values or behaviors elsewhere.

## Capabilities

### New Capabilities

- `backend-runtime`: Rust cutover, SQLite migration and rollback, HTTP/SSE and MCP compatibility, secure deployment defaults.
- `installable-pwa`: platform-specific installation, versioned offline shell, opt-in offline task views, and push notifications.
- `mobile-home-header`: responsive, accessible Home navigation without clipped actions.
- `open-tasks`: the `/p/all` all-projects screen (all four views, project badges), shared task details, and navigation/synchronization behavior.
- `task-field-visibility`: reversible, durable per-project presentation preferences for tasks.

### Modified Capabilities

None. This repository has no baseline OpenSpec capabilities yet.

## Impact

- Backend: `server/`, `mcp/`, SQLite migrations, runtime/development scripts, and existing `test/*.test.js` behavior coverage. `shared/*.js` consumers in the browser remain supported.
- Frontend: `web/src/components/Home.jsx`, task-details components, router, Zustand state, REST/SSE client, and `web/src/pwa.js`. Production assets in `web/public/`, Vite build, and Axum routing must agree on cache and deep-link handling.
- Existing operators need the new runtime and must back up SQLite before cutover. No mandatory change to project/task data, MCP tool inputs, reverse-proxy origin, or default database path.
- Not in scope: accounts or public multi-user hosting, native app distribution, offline writes or conflict resolution, making hidden fields private, or redesigning the board/calendar.
