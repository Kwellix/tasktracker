# mobile-home-header Specification

## Purpose

Keep the Home dashboard header within the viewport without removing task-management and installation actions on narrow displays.

## Requirements

### Requirement: Home header fits and exposes all actions
The Home header SHALL fit the usable viewport at widths from 320 CSS pixels and up, including safe-area insets, with readable branding and no horizontal document scroll introduced by the header. Calendar, agent inbox and its unread indication, chat, reminders, theme picker, conditional Install, and New project SHALL remain accessible by touch and keyboard. Secondary actions MAY be placed in a labelled overflow menu on narrow screens. Icon-only controls MUST have accessible names, and opening any popover from that menu SHALL yield a usable dialog or menu without nested focus traps.

#### Scenario: All optional controls at 320 pixels
- **WHEN** the Home header is shown at 320 CSS pixels with Install available and an unread inbox badge
- **THEN** branding and primary action fit, no action is clipped or off-screen, and a user can reach every visible or collapsed action and the unread indication

#### Scenario: Wider layout and keyboard use
- **WHEN** a user switches between narrow and desktop widths or navigates with keyboard only
- **THEN** action placement remains intelligible with no duplicate focus targets and focus returns to a meaningful control after a menu or dialog closes
