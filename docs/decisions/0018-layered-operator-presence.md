# ADR-0018: Layered, server-authoritative operator presence

Status: Accepted. Amended by ADR 0357: a Night Watch turned on by hand stays on.

## Context

Swarm needs to route attention differently when the operator is actively
working at the Hive, away from the computer, or intentionally running a Night
Watch. A browser tab alone cannot authoritatively answer that question: tabs
may be hidden or suspended, devices can disconnect, and operating-system lock
signals are permission-gated and browser-specific.

Presence affects interruption and notification policy. It must not become an
authorization signal, a permanent activity log, or a timer-driven source of
business truth.

## Decision

Swarm derives one effective operator-presence mode from bounded,
expiring per-device observations plus an optional explicit override.

- Effective modes are At Hive, Away, and Night Watch.
- Automatic mode prefers a current active observation, then a current locked or
  idle observation, and otherwise resolves to Away after observations expire.
  Recent interaction may bridge a hidden tab, but must not override that same
  device's explicit locked/idle observation. Browser visibility changes preserve
  the latest OS lock/idle state until the detector reports a change.
- An explicit At Hive, Away, or Night Watch override wins until the operator
  returns to Automatic.
- Each device reports only its stable random device ID, class, observation
  state, and expiry. No activity content, window title, or keystrokes are
  retained.
- Device observations are capped at 16 per Hive. Expired records are pruned
  before admitting a replacement.
- The browser uses one 60-second heartbeat. Active observations expire after
  150 seconds; hidden, idle, and locked observations use bounded state-specific
  leases.
- Chromium Idle Detection may improve locked and idle classification only after
  an explicit operator permission action. Lack or denial of that capability is
  a supported state, not a failure.
- A content-free `presence_changed` event is emitted only when effective
  presence changes. Repeated heartbeats do not churn the control-room feed.
- Presence tunes attention routing and future notification delivery. It never
  grants control, authenticates a device, or overrides the operator-engagement
  lease in ADR-0012.
- Night Watch is initially an explicit mode. Scheduling and lock-driven policy
  may be added later without changing the stored presence contract.

### Approved maturity transition

The middle mode is Reachable: the operator may answer on a phone without being
engaged at the desktop. Automatic At Hive requires fresh desktop activity; fresh
mobile activity cannot override a desktop lock or suppress Reachable notification
policy. Reachable without fresh evidence is an availability policy, not proof
that a phone is online. Existing explicit At Hive overrides remain explicit intent.
Device precedence is a domain policy over at most sixteen observations, not SQL
business logic. Desktop activity wins, then lock evidence, then mobile activity,
then inactivity; expired observations supply no evidence.

For installed-client/database continuity, Reachable retains the existing `away`
wire/storage token and `away` autonomy-policy field. The presence adapter owns
this stable mapping; it is not a fourth mode or a new permission level. A future
versioned contract migration may rename those keys only when supported clients
and stored preferences migrate together. No parallel compatibility path is added.

The daily-driver program supersedes indefinite Night Watch override precedence:
support a daily schedule in an explicitly configured time zone plus manual
enable/disable. An explicit desktop app return ends both manual and current
scheduled Night Watch; mobile activity and background heartbeats do not. Dismiss
the current schedule occurrence through its end, allowing the next night's
occurrence. Explicit Automatic may re-enable the current schedule window.

Window starts are inclusive, ends exclusive, and equal endpoints are invalid.
Overnight windows belong to their starting local date. Repeated local hours share
that occurrence, preventing DST fallback from undoing a desktop dismissal. The
clock adapter must use the configured zone, not the server zone, and validate DST
conversion. Policy owns no timer; adapters evaluate it from current clock evidence.

The domain policy is the first implementation step, not an active schedule:
durable settings, clock conversion, explicit return events, API/UI wiring, and
end-to-end verification remain required before this behavior is available.

Schedule configuration is one row per operator, initially absent (no automatic
bedtime). Validate its named IANA zone and local window before writing; preserve
the manual mode when upgrading. Schema 125 stores the schedule and a nullable
dismissed occurrence. Settings changes and their presence event are atomic;
identical saves do not churn events. UTC instants are converted using the bundled
IANA data via [Chrono-TZ](https://docs.rs/chrono-tz/0.10.4/chrono_tz/), avoiding
machine-local offsets. Updating zone data follows the dependency/update lifecycle.
Clock conversion and durable settings alone do not activate a schedule: effective
presence evaluation and desktop-return commands must be wired together next.

## Consequences

Desktop and mobile clients share one durable, privacy-minimal view of operator
availability. Temporary network loss degrades safely to Away, manual intent is
preserved, and optional platform capabilities can improve the experience
without making Chromium a required architecture layer.

Push transport remains a separate step. A future service worker may handle
push display and notification navigation only; it must not cache application
assets or become presence authority.

## Validation

- Migration tests prove upgrades through schema 14 and the bounded tables.
- Persistence tests cover precedence, expiry, capacity, and event de-duplication.
- HTTP tests cover authentication, observations, manual overrides, and reads.
- Browser tests cover single-owner heartbeat cleanup, bounded in-flight writes,
  visibility changes, lock-capability fallback, and settings controls.
