## Purpose

Make the dashboard’s open-task count actionable inside the project screen’s List view, with an all-projects scope and shared task details, without a separate Open tasks page.

## ADDED Requirements

### Requirement: All-projects List scope matches the Home count
The project screen SHALL keep its **Board · List · Timeline · Calendar** views for the selected project. Its **List** view SHALL also offer an **All projects** scope reachable from the project switcher and used by default when the Home **Open tasks** tile is activated (including at zero tasks), opening `/tasks/open` in the shared project shell with the project switcher, title/stats and task detail overlay. All-projects List SHALL include exactly the tasks counted by Home: non-archived tasks in non-done columns of non-archived projects, including non-done hidden columns. Home project-tag filters SHALL NOT scope this global tile or scope. Rows SHALL be grouped only under projects with matching tasks, in saved project order, and ordered within each project by column and task position with stable ID ties. A row SHALL include its title, status and meaningful existing priority/deadline metadata when present. The list MUST provide distinct loading, empty, and retryable failure states and pagination.

#### Scenario: Mixed project and task states
- **WHEN** projects contain visible non-done, hidden non-done, done, and archived tasks, including tasks in an archived project
- **THEN** only current Home-count members are displayed in the all-projects List scope, without duplicates, and the sum across the full loaded result matches the Home count for the same underlying data

#### Scenario: More than one page of open tasks
- **WHEN** a workspace contains more qualifying tasks than one response can hold, including a project that spans two pages
- **THEN** subsequent pages continue the same project group with no lost or duplicated rows, and there is no silent cap from the generic search endpoint

#### Scenario: Zero tasks or the API fails
- **WHEN** the Open tasks tile is activated with zero tasks or the all-projects request fails
- **THEN** the screen distinguishes an actual empty result from a failure and provides the appropriate recovery action

#### Scenario: Project-scoped List stays available
- **WHEN** a user opens a project screen and selects **List**
- **THEN** the list shows only that project’s tasks grouped by column, honours its search/tag/due filters, excludes hidden columns, and still offers the other project views; selecting **All projects** switches to the global scope

### Requirement: Rows open shared task details in place
Activating a row by pointer, touch or keyboard SHALL open its existing full-detail experience over the list, with the correct project’s columns, settings and task data. The task detail URL `/tasks/open/:id` SHALL support direct load and refresh, independent of which list pages have loaded. Browser Back or closing the sheet from a row SHALL return to the same list with scroll and focus restored where possible, without navigating to a project board. Directly loading a detail URL and closing it SHALL return to `/tasks/open`, not an unrelated previous page. Existing board and reminder task navigation SHALL continue to work.

#### Scenario: Switch from project A to details for project B
- **WHEN** a user reaches all-projects List and opens a row in project B
- **THEN** status and move options reflect project B, edits address only that task, and closing restores the list rather than showing project A or B’s board

#### Scenario: Direct link, deleted task, or browser history
- **WHEN** the browser refreshes a detail URL, moves Back/Forward after clicking a row, or the requested task is no longer open
- **THEN** the app shows the matching open task or a clear unavailable-task state, respects history, and can always return to the list

### Requirement: Group membership updates after edits
Successful edits affecting rows or list membership, whether local, in another tab, or from MCP, SHALL reconcile the list, including completion/reopen, archive/delete/restore, project moves and changes to column done flags. Local edits MUST NOT depend solely on receiving their own SSE event. An already open sheet SHALL keep a coherent task identity across project moves; when the task can no longer be viewed here, the screen SHALL clearly signal this and recover to the list rather than displaying stale actions.

#### Scenario: Completing, moving, or deleting a task
- **WHEN** a task is completed by the current window, moved across projects by another window, or deleted via another client
- **THEN** it disappears or moves to the correct group, details never target a different task, and returning from details does not lose the list route
