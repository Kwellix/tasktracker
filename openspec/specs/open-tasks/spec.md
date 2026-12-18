# open-tasks Specification

## Purpose

Make the Home open-task count and all-project work actionable inside the shared project screen at `/p/all`, with every project view and shared task details, without a separate Open tasks page.

## Requirements

### Requirement: All projects screen `/p/all` spans active projects in every view
The application SHALL keep each project screen's **Board · List · Timeline · Calendar** views. Selecting the Home **Open tasks** tile, the project switcher's **All projects** entry, or visiting `/p/all` SHALL open the same shell in all-projects mode with all four views and the shared search/due/tag filters. All-projects mode SHALL load every active project's columns (respecting hidden columns in Board/List/Timeline) and every non-archived task, including done columns, and exclude archived projects and archived tasks. All-projects **Board and List** SHALL merge columns/rows with the same status name across projects in saved project/column order, keeping unique statuses separate; dragging a card into a merged Board column SHALL move it to the matching status column in the task's own project (or leave it unchanged if that project has no such status). It SHALL hide project-only mutations (New task, Add column, column menus, Archive) and allow task details, completion, edits and drag movement through the task's real project. Legacy `/tasks/open` and `/tasks/open/:id` URLs SHALL redirect to `/p/all` and `/p/all?task=:id`.

#### Scenario: Mixed project, column and task states
- **WHEN** active projects contain visible non-done, hidden-column, done-column and archived tasks, and another project is archived
- **THEN** Board, List, Timeline and Calendar under `/p/all` show tasks from active projects only, hide tasks in hidden columns where columns are hidden, exclude archived tasks and archived projects, and include done-column tasks in Board/List

#### Scenario: Project-scoped views remain unchanged
- **WHEN** a user opens a project `/p/:id` and switches among Board, List, Timeline and Calendar
- **THEN** the views show only that project's tasks, keep project mutations, honour filters and hidden columns, and persist the selected view

#### Scenario: Legacy Open tasks URL
- **WHEN** a browser opens `/tasks/open` or `/tasks/open/12`
- **THEN** it lands on `/p/all` or `/p/all?task=12` without rendering a separate list page

### Requirement: Cards and rows in all-projects mode identify their project
Every task card in all-projects Board (and dragging overlay) and every task row/chip in all-projects List, Timeline and Calendar SHALL show the task's project identity (icon and project name badge), using the task's own project even after moves or detail edits. All-projects Board and List SHALL group columns/rows by status name across projects (same-named columns from different projects share one column/section in saved project/column order, unique columns get their own), and every card/row SHALL keep its project badge. Timeline project headers and the project switcher SHALL still navigate to the project's screen.

#### Scenario: Two projects with similar column names
- **WHEN** `/p/all` shows an Open column for project A and an Open column for project B in Board or List
- **THEN** each card/row visibly carries its own project's badge, Board and List merge both into one Open column/section (unique statuses keep their own), dragging into a merged status resolves to the task's project column, and details open in that task's project context

#### Scenario: Narrow-screen project header
- **WHEN** `/p/all` or a project screen is open on a 320–390px viewport
- **THEN** the header lays out title/stats, compact New task/More actions, four fully visible view tabs, search/tag/hidden, and a single-line due filter without overlap or horizontal page overflow; secondary actions open from the More actions menu as sheets/popovers

### Requirement: Shared task details at `/p/all?task=:id`
Activating a card, row, timeline item or calendar task under `/p/all` SHALL open the shared detail overlay over the mounted view with the task's own project columns, settings and fields. `/p/all?task=:id` SHALL support direct load and refresh for any non-archived task including done tasks; archived or missing tasks SHALL show a clear unavailable state with a return action. Closing a detail pushed from a view SHALL return to the previous view/history; closing a directly loaded detail SHALL return to `/p/all`. Edits, completion, archiving, deletion, project moves and project-wide field hiding SHALL reconcile the all-projects snapshot and open detail.

#### Scenario: Switch from project A to details for project B
- **WHEN** a user opens a done or open task in project B from `/p/all`
- **THEN** status, columns, move targets and hidden-field preferences reflect project B, edits address only that task, and closing restores the all-projects view and chosen view mode

#### Scenario: Direct link, archived task, or history
- **WHEN** the browser refreshes `/p/all?task=:id`, moves Back/Forward after opening a detail, or the task is archived/deleted elsewhere
- **THEN** the matching task or a clear unavailable state is shown, history behaves consistently, and the user can return to `/p/all`

### Requirement: All-projects screen works offline read-only
When offline data is enabled, the last successful `/api/all/board` and opened task contexts SHALL be saved under bounded snapshots; offline `/p/all` and `/p/all?task=:id` SHALL render saved data read-only with the offline banner, with no queued mutations, and authoritative 404/401/403 SHALL purge the affected snapshot.

#### Scenario: Offline reload of `/p/all`
- **WHEN** the user visited `/p/all` while online, enabled offline data, then reloads it without connectivity
- **THEN** the saved columns and tasks render with the offline banner and disabled edits, and clearing or disabling offline data removes them
