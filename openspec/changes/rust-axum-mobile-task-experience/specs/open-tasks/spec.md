## Purpose

Make the dashboard’s open-task count actionable by offering a direct, navigable cross-project list and task details without a board detour.

## ADDED Requirements

### Requirement: Grouped screen matches the Home count
Activating the Home **Open tasks** tile, including at zero tasks, SHALL open `/tasks/open`. The screen SHALL include exactly the tasks counted by Home: non-archived tasks in non-done columns of non-archived projects, including non-done hidden columns. Home project-tag filters SHALL NOT scope this global tile or screen. Cards SHALL be grouped only under projects with matching tasks, in saved project order, and ordered within each project by column and task position with stable ID ties. A card SHALL include its title and status and meaningful existing priority/deadline metadata when present. The list MUST provide distinct loading, empty, and retryable failure states and a way back to Home.

#### Scenario: Mixed project and task states
- **WHEN** projects contain visible non-done, hidden non-done, done, and archived tasks, including tasks in an archived project
- **THEN** only current Home-count members are displayed, without duplicates, and the sum across the full loaded result matches the Home count for the same underlying data

#### Scenario: More than one page of open tasks
- **WHEN** a workspace contains more qualifying tasks than one response can hold, including a project that spans two pages
- **THEN** subsequent pages continue the same project group with no lost or duplicated cards, and there is no silent cap from the generic search endpoint

#### Scenario: Dashboard shows zero or the API fails
- **WHEN** the tile is activated with zero tasks or the screen’s online request fails
- **THEN** the screen distinguishes an actual empty result from a failure and provides the appropriate recovery action

### Requirement: Cards open shared task details in place
Activating a card by pointer, touch or keyboard SHALL open its existing full-detail experience over the list, with the correct project’s columns, settings and task data. The task detail URL `/tasks/open/:id` SHALL support direct load and refresh, independent of which list pages have loaded. Browser Back or closing the sheet from a card SHALL return to the same list with scroll and focus restored where possible, without navigating to a project board. Directly loading a detail URL and closing it SHALL return to `/tasks/open`, not an unrelated previous page. Existing board and reminder task navigation SHALL continue to work.

#### Scenario: Switch from project A to details for project B
- **WHEN** a user reaches Open tasks from another screen and opens a card in project B
- **THEN** status and move options reflect project B, edits address only that task, and closing restores the list rather than showing project A or B’s board

#### Scenario: Direct link, deleted task, or browser history
- **WHEN** the browser refreshes a detail URL, moves Back/Forward after clicking a card, or the requested task is no longer open
- **THEN** the app shows the matching open task or a clear unavailable-task state, respects history, and can always return to the list

### Requirement: Group membership updates after edits
Successful edits affecting cards or list membership, whether local, in another tab, or from MCP, SHALL reconcile the list, including completion/reopen, archive/delete/restore, project moves and changes to column done flags. Local edits MUST NOT depend solely on receiving their own SSE event. An already open sheet SHALL keep a coherent task identity across project moves; when the task can no longer be viewed here, the screen SHALL clearly signal this and recover to the list rather than displaying stale actions.

#### Scenario: Completing, moving, or deleting a task
- **WHEN** a task is completed by the current window, moved across projects by another window, or deleted via another client
- **THEN** it disappears or moves to the correct group, details never target a different task, and returning from details does not lose the list route
