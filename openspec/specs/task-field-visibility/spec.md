# task-field-visibility Specification

## Purpose

Let users simplify task details for every task in a project and later restore the original fields without deleting or altering their data.

## Requirements

### Requirement: Hide optional fields for the project and restore them through Hidden
The task detail view SHALL allow users to hide or restore individual optional fields/sections: Priority, Deadline, Start, Repeat, Estimate, Time spent, Tags, Description, Subtasks, and Note. Hiding or restoring a field through any task SHALL apply that field to every task in the same project, including the other tasks on the board and all-projects screen, new tasks, generated repeats, and tasks moved into the project from another project. It SHALL expose an accessible **Hidden** disclosure or submenu listing hidden field labels for the project, with an individual restore action for each; restored fields SHALL appear in their original layout order. Title, Status, task identity and core task actions MUST remain visible. A project without preferences SHALL show all fields; another project MUST be unaffected. Hidden means omitted from the normal detail layout, not secret, deleted, or disabled in other workflows.

#### Scenario: Hide two populated fields and restore one
- **WHEN** a user hides Description and Deadline on one task, opens another task in the same project, closes and reopens it, then restores Description from Hidden
- **THEN** the exact description is shown in its original place, Deadline is still hidden on every task in that project without clearing or rescheduling it, and tasks in another project are unaffected

#### Scenario: Timer, recurrence, search and subtasks retain behavior
- **WHEN** a user hides running Time spent, Repeat, a searchable Note or Subtasks
- **THEN** the timer keeps running, repeat behavior is unchanged, note content remains searchable, and the checklist and task card summaries are not removed

#### Scenario: Hide a field while it has an unsaved edit
- **WHEN** a user saves visibility for a text field with a pending edit
- **THEN** the edit is first persisted or reported as a failure, never silently discarded because the field disappears

### Requirement: Visibility is durable, project-scoped and validated
Visibility SHALL persist per project in SQLite across reloads, devices, and browser views, without changing task timestamps or values used by the domain. An existing per-task preference from schema v12 SHALL fold into its project's union on migration. Archiving, restoring or moving a task between columns within the same project SHALL retain the project's preference; moving a task to another project SHALL use the destination project's preference; a new task, including a generated repeat, SHALL inherit its project's preference. Deleting a task SHALL NOT clear the project's preference; deleting the project SHALL remove it. Visibility updates MUST be idempotent, reject attempts to hide unknown or required fields, and not overwrite unrelated task edits. Failed changes SHALL leave or restore the last confirmed presentation and expose an error. Offline details SHALL honor the saved visibility but disallow changes until reconnected.

#### Scenario: Concurrent field changes and task edits
- **WHEN** two tabs independently hide two different optional fields on tasks in the same project while a normal task edit takes place
- **THEN** both hidden flags apply to all tasks in the project and the task edit is preserved, and open views converge after live updates

#### Scenario: Task lifecycle and invalid request
- **WHEN** a task moves between projects, is archived/restored, or produces a repeat, and a client sends a hide request for Title or an unknown key
- **THEN** visibility follows the project scope, the repeat inherits its project's preferences, and invalid requests do not change stored visibility or content

#### Scenario: Upgrade from per-task preferences
- **WHEN** an existing v12 database contains hidden fields on one or more tasks in a project
- **THEN** the v13 migration records the union of those fields for that project, removes the old per-task table, and every task in the project reports the project's hidden fields
