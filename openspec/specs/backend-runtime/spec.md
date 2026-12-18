# backend-runtime Specification

## Purpose

Preserve Task Tracker’s data and client-facing contracts while replacing the backend runtime, including the unattended reminder service and the local MCP server.

## Requirements

### Requirement: Existing databases work in place
The server and the MCP command SHALL open the same existing SQLite database at `TASKTRACKER_DB` or `~/.tasktracker/tasktracker.db`. Upgrading supported legacy schemas SHALL preserve IDs, relationships, ordering, dates, task content, calendar blocks, tags, timer state, approvals, valid claims, settings, VAPID keys, subscriptions, and the reminder delivery log. Bootstrapping a new database SHALL preserve existing seed behavior. Reopening the database SHALL NOT reseed it or rotate keys, and an unsupported newer schema MUST fail without rewriting it.

#### Scenario: Upgrade an existing database and reopen it
- **WHEN** the new server and MCP command are started against a copy of a populated legacy database and both are then restarted
- **THEN** both see the same preserved records and identifiers, existing browser subscriptions retain their key, and there is no duplicate seed data

#### Scenario: Database from a newer unsupported release
- **WHEN** the database schema version is newer than the binary supports
- **THEN** the process exits with an actionable schema error and leaves the existing database unmodified

### Requirement: REST and assistant compatibility
The backend SHALL preserve existing demonstrated method/path combinations, query and body semantics, status codes, response fields, and media types. This includes board and project views, workspace mutations, tags, subtasks, due dates/repeats, timers, calendar work hours/recurrence/planning, agent approval and claims, AI provider setup/models, chat, transcription, and speech. Provider keys and backend secrets MUST NOT be returned through settings or transcript errors. Unknown `/api/` routes MUST NOT serve the HTML app shell.

#### Scenario: Partial patch and atomic domain action
- **WHEN** a client clears an optional field with the existing representation, omits unrelated fields, and completes a repeating task
- **THEN** omitted fields remain unchanged, the selected field clears, and task completion and creation of the next repeat are committed together

#### Scenario: Chat streaming and voice contracts
- **WHEN** a client uses existing chat, raw-audio transcription, or speech endpoints against a configured test provider
- **THEN** chat starts streaming as `text/plain` and aborts upstream on disconnect, transcription accepts its existing audio media types and size limit, and speech returns the provider audio media type with `Cache-Control: no-store`

#### Scenario: Error versus frontend navigation
- **WHEN** a client requests an unknown API endpoint, an invalid entity payload, or a valid React deep link
- **THEN** the API returns the appropriate JSON error and status for the first two, and only the application navigation returns its HTML shell

### Requirement: Browser live updates and reminder delivery
`/api/events` SHALL keep its `change`/`reminder` event contract and notify connected clients of successful HTTP and independent database writes, including MCP writes. `change.origin` SHALL identify the originating tab for single-tab HTTP mutations and SHALL NOT cause other concurrent commits to be skipped. Failed transactions MUST NOT produce successful change events. Deadline and calendar notifications SHALL preserve existing eligibility, de-duplication, subscription cleanup, and deep links.

#### Scenario: Two tabs and a separate MCP process edit concurrently
- **WHEN** two tabs send changes with different client IDs and MCP writes to the same DB
- **THEN** other tabs receive indications for committed changes, each tab may skip only its own change, and MCP writes are picked up without restarting or reloading manually

#### Scenario: Restart with reminders already delivered
- **WHEN** the scheduler resumes after restart with sent reminder records and an expired push subscription
- **THEN** it does not resend already logged occurrences, delivers newly eligible notifications, and removes the subscription only after a provider expiration response

### Requirement: MCP compatibility without a running web server
The local MCP stdio command SHALL expose all existing tools with their input schemas and result/error contracts and operate against the same file even when Axum is not running. It SHALL preserve ask-first and auto modes, approval item selection, request lookup, and claims with leases and session cleanup. Stdout SHALL contain only protocol messages.

#### Scenario: Agent asks first and user approves a subset
- **WHEN** an agent submits a multi-item change in ask-first mode, then a user approves selected items in the browser
- **THEN** no write occurs before approval, only selected valid items are applied, and the agent can retrieve the outcome using the original request ID

#### Scenario: Agent works while HTTP is stopped
- **WHEN** a stdio client lists tools and reads the board with no web process listening, then closes a session with active claims
- **THEN** tools function without HTTP, and the session’s claims are released without disturbing other agents’ claims

### Requirement: Single backend runtime and private defaults
Production HTTP and MCP commands SHALL run without Node, preserve the `HOST` and `PORT` settings and localhost-only `127.0.0.1:1717` default, and respect the configured frontend asset directory. Operator instructions SHALL describe switching direct Node entry points to the Rust binary, backing up and restoring SQLite, and reaching the app on mobile over an HTTPS origin behind private access controls. Setup MUST NOT require publicly exposing the unauthenticated API.

#### Scenario: Start without Node
- **WHEN** an operator runs the documented Rust `serve` command with prebuilt frontend assets and no Node runtime
- **THEN** the API and the React app respond on the configured listener, with only loopback access by default

#### Scenario: Frontend assets after a build
- **WHEN** a client requests the HTML shell, the manifest, the service worker, a fingerprinted asset, or a missing static asset
- **THEN** the first three are revalidated, the fingerprinted asset is immutable, and the missing asset is not a successful HTML response
