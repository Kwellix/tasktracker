## Purpose

Let users simplify the task details for an individual task and later restore the original fields without deleting or altering their data.

## ADDED Requirements

### Requirement: Hide optional fields and restore them through Hidden
The task detail view SHALL allow users to hide or restore individual optional fields/sections: Priority, Deadline, Start, Repeat, Estimate, Time spent, Tags, Description, Subtasks, and Note. It SHALL expose an accessible **Hidden** disclosure or submenu listing hidden field labels, with an individual restore action for each; restored fields SHALL appear in their original layout order. Title, Status, task identity and core task actions MUST remain visible. Tasks without preferences SHALL show all fields. Hidden means omitted from the normal detail layout, not secret, deleted, or disabled in other workflows.

#### Scenario: Hide two populated fields and restore one
- **WHEN** a user hides Description and Deadline on one task, closes and reopens it, then restores Description from Hidden
- **THEN** the exact description is shown in its original place, Deadline is still hidden without clearing or rescheduling it, and another task is unaffected

#### Scenario: Timer, recurrence, search and subtasks retain behavior
- **WHEN** a user hides running Time spent, Repeat, a searchable Note or Subtasks
- **THEN** the timer keeps running, repeat behavior is unchanged, note content remains searchable, and the checklist and task card summaries are not removed

#### Scenario: Hide a field while it has an unsaved edit
- **WHEN** a user saves visibility for a text field with a pending edit
- **THEN** the edit is first persisted or reported as a failure, never silently discarded because the field disappears

### Requirement: Visibility is durable, isolated and validated
Visibility SHALL persist per task in SQLite across reloads, devices, and browser views, without changing task timestamps or values used by the domain. A task move, archive, or restore SHALL retain the preference; a new task including a generated repeat SHALL begin with defaults. Visibility updates MUST be idempotent, reject attempts to hide unknown or required fields, and not overwrite unrelated task edits. Failed changes SHALL leave or restore the last confirmed presentation and expose an error. Offline details SHALL honor the saved visibility but disallow changes until reconnected.

#### Scenario: Concurrent field changes and task edits
- **WHEN** two tabs independently hide two different optional fields while a normal task edit takes place
- **THEN** both hidden flags and the task edit are preserved and open views converge after live updates

#### Scenario: Task lifecycle and invalid request
- **WHEN** a customized task moves, is archived/restored, or produces a repeat, and a client sends a hide request for Title or an unknown key
- **THEN** the original customization follows the original task only, the repeat starts uncustomized, and invalid requests do not change stored visibility or content
