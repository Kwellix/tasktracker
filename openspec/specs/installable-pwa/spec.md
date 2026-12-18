# installable-pwa Specification

## Purpose

Give phone and desktop users a reliable install and standalone launch experience, bounded and explicit offline task access, and supported OS notifications.

## Requirements

### Requirement: Browser-appropriate install and standalone mode
Task Tracker SHALL be installable from a secure origin on supported desktop and Android Chromium browsers and in iOS/iPadOS Safari via Share → Add to Home Screen. The app SHALL expose the native install action when supplied, and clear browser-specific instructions when a native in-app prompt is unavailable but a manual install route is known. It MUST NOT show a misleading install prompt in standalone mode, on unsupported platforms, or over insecure LAN HTTP; on insecure mobile connections it SHALL explain that HTTPS is required. Installation SHALL use the app’s existing origin identity, correct icons, and standalone launch. Core screens and dialogs SHALL remain reachable with device safe areas, in portrait/landscape, and with the mobile keyboard open.

#### Scenario: Install in Android Chrome
- **WHEN** Android Chrome offers installation from a secure origin
- **THEN** Install launches its native prompt on tap, dismissing it leaves a usable web app, and accepting it opens the same app from the launcher in standalone mode without a repeated prompt

#### Scenario: Install in iOS Safari
- **WHEN** Safari is opened on an iPhone or iPad that supports adding the app to the Home Screen and does not offer a JavaScript install prompt
- **THEN** Install explains the Share → Add to Home Screen path and the launched icon opens a standalone app with tappable controls clear of safe-area obstructions

#### Scenario: Service worker or install API is unavailable
- **WHEN** a user opens the app on insecure LAN HTTP, an unsupported browser, or under settings that deny service-worker registration
- **THEN** the web app still loads normally, unsupported capabilities are explained rather than reported as active, and there is no crash or stuck spinner

### Requirement: Offline shell and version-safe updates
After one successful online launch and completed service-worker setup, the installed app SHALL render its shell without the network, including when launched directly on an application route. Asset and shell updates SHALL avoid mixing versions, avoid taking over an active edit unexpectedly, and NOT cache failed responses as a new shell or delete unrelated origin caches. Offline navigation MUST NOT substitute HTML for API or static asset requests.

#### Scenario: Offline cold start from a bookmarked route
- **WHEN** the installed app has completed its first online setup and is opened at a valid deep link with the network disconnected
- **THEN** HTML, script, styles, and critical artwork load, and the app shows the cached view or a meaningful unavailable-offline state rather than a blank screen

#### Scenario: Update while editing
- **WHEN** a new build becomes available while a user has an active draft or old tab
- **THEN** the current page remains usable without a forced reload and the new version is activated through a new launch or an explicit confirmed refresh with a complete matching shell

### Requirement: Opt-in, read-only offline task snapshots
The app SHALL let a user explicitly enable or disable offline task data on this device. Offline mode SHALL show previously visited Home, the all-projects screen (`/api/all/board`), project boards and opened task contexts from bounded local snapshots, mark them stale/read-only, and explain what is not available. With no snapshot or no opt-in, the shell MUST show a clear unavailable-offline state. Chat, proposals, settings, voice/audio, calendar data, the live stream, and mutation requests MUST NOT be stored as offline API snapshots. Task cache must not be used to bypass an HTTP denial or not-found response. Disabling offline data SHALL clear its snapshots from this origin; reconnecting SHALL refresh the active view and never queue writes.

#### Scenario: Use an opted-in device without the server
- **WHEN** a user enables offline task data, views a project and a task online, then launches offline
- **THEN** stored views remain readable with last-synced information, editing is unavailable, and an unvisited route shows a retryable offline state without inventing data

#### Scenario: No opt-in, revocation, or reconnect
- **WHEN** offline reads have not been enabled, the user clears the offline snapshot store, or the server denies access to a previously cached route
- **THEN** the app does not display saved task content in those cases
- **AND** after the server is reachable and returns a successful response the current views refresh, with no pending mutations replayed

### Requirement: Platform-appropriate reminders
On capable browsers, including supporting installed iOS/iPadOS apps, the app SHALL request push permission only from a user gesture, expose working enable/disable/test controls, and distinguish permission denied, install required, unsupported, offline, and delivery errors from an active subscription. Existing subscriptions SHALL continue after the Rust cutover. A notification tap SHALL focus the appropriate app or open it and navigate to the target task or calendar; the same reminder SHALL NOT be shown twice via simultaneous SSE and Web Push.

#### Scenario: Apple platform requires Home Screen installation for push
- **WHEN** a browser context cannot subscribe before installation but an installed app on that device can
- **THEN** the browser view explains the requirement and the installed app requests permission from the user’s tap on Enable

#### Scenario: Tap a notification for an existing task
- **WHEN** a deadline notification is tapped while the PWA is closed or already foregrounded on another screen
- **THEN** the correct task opens in an app window and no external origin is opened by a notification payload
