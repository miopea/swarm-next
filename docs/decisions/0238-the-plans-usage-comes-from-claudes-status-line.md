# 0238 — The plan's usage comes from Claude's status line

- Status: Accepted; decision 5 amended by ADR 0365 (the percentage is kept over time)
- Date: 2026-12-09

## Context

The operator wants to see how much of their Claude plan is used without leaving
Swarm: the weekly percentage, the five-hour percentage on a plan that has one,
and on hover when each resets and which account is signed in. They switch
accounts while workers run, so the account matters as much as the numbers.

Claude's `/usage` screen is interactive. Measured on Claude Code 2.1.340,
`claude -p "/usage"` gives no answer: it ran until a 60-second timeout killed
it.

A status line command is the documented way out. Claude hands the command a
JSON document on stdin, and on a Claude.ai plan it carries `rate_limits`. Each
window it has is an object with `used_percentage` (0 to 100) and `resets_at` in
Unix seconds. The windows are `five_hour` and `seven_day`, and either may be
absent. Claude drops a window once it resets, and sends no `rate_limits` before
the session's first API response. Claude runs the command after each assistant
message, so the reading goes quiet when the session does.

Measured with a probe status line on an Ultra plan:

| Field | Value |
| --- | --- |
| `rate_limits.seven_day` | `used_percentage` 18, `resets_at` an integer |
| `rate_limits.five_hour` | absent: an Ultra plan has no five-hour window |
| any account field | none among the input's 18 top-level keys |

So the account has to come from somewhere else. Claude keeps the signed-in
account in its own config file, `.claude.json`, under `oauthAccount`. That object
holds the email address and the plan's display name, for example "Ultra".

Before this change, nothing Swarm writes set a status line. Neither the
operator's settings nor the worker startup settings have one.

## Decision

1. **Each Claude worker gets a status line command,** `swarm-terminal-host
   provider-status-line`, in the startup settings Swarm writes. It prints
   nothing, so the status line stays empty. A probe rendered the same screen
   with it and without it, row for row, so the screen reading is unchanged. If
   the operator's worker settings already name a status line, Swarm keeps
   theirs. That worker then reports no reading.

2. **The helper reads `rate_limits` and nothing else of its input.** Each window
   is read on its own, so a window Claude writes in another shape is lost alone.
   The percentage is rounded down, so a window never shows as spent before it
   is. It is also clamped to 0 to 100. A `resets_at` that is not an integer is
   not read. From `.claude.json` the helper reads only `oauthAccount`'s email
   address and plan name, each bounded. It reads the file Claude uses: under
   `CLAUDE_CONFIG_DIR` when that is set, and in the home directory otherwise.
   The helper runs as Claude's child, so it sees what Claude sees.

3. **The reading travels as a compact report on the request every Claude hook
   already uses.** It goes under Swarm's own event name, `SwarmPlanUsage`, which
   no Claude hook carries. The engine protocol does not move. The host applies
   it only from the live provider's capability, and only about the conversation
   it is running, as with every turn report.

4. **The host keeps the newest reading on that session's turn report.** An older
   reading never replaces a newer one, because two status line runs can finish
   out of order. A reading never starts a turn report. A report's presence is
   what makes the API trust the hooks over the screen, and Claude has no reading
   before a prompt has been taken.

5. **The API keeps the newest reading across all sessions, in memory.** Each
   roster look gathers them. It is never written down, and a restarted API
   finds it again on its next look. A change to what the header shows publishes
   `workers_changed`, the kind the page already follows. That is at most one
   event per look, and a reading that differs only in its time publishes
   nothing. `GET /api/v1/usage/plan` serves the reading, leaving out any window
   whose reset has passed.

6. **The sidebar header shows it beside "Control room":** "Week N%", and "5h N%"
   only when the plan has that window. Hover or keyboard focus shows each
   window's reset time and countdown, the signed-in account and plan, and how
   old the reading is. Escape dismisses the details, a click toggles them, and
   the pointer can move onto them without closing them. A window leaves the
   header when it resets, without waiting for another reading.

## Rejected

- **`claude -p "/usage"`.** It does not answer.
- **Asking Anthropic's usage endpoint with the account's token.** Swarm would
  have to read the OAuth token, which it never does.
- **A new control-room event kind.** The event table's kinds are a schema
  constraint, so a new kind is a migration. `workers_changed` already describes
  where the reading comes from.
- **A refresh interval on the status line.** Running it more often adds no new
  data, because the windows change only with API responses. It would only make
  an old reading look new.
- **Choosing one worker's reading.** Accounts are not per worker. The newest
  reading is the latest thing Claude said, and its age is shown.

## Consequences

- Every Claude worker runs the helper after each assistant message: one small
  local request, plus one read of `.claude.json` (about 300 KB on the operator's
  Hive).
- The operator's own status line in user settings would be replaced in worker
  sessions, because startup settings take precedence over user settings. None
  exists today. A status line in the operator's worker settings is kept.
- Workers on two accounts at once make the header follow whichever spoke last.
  The details name the account, so this is visible rather than hidden.
- Phone layouts hide the sidebar header, so the reading does not appear there.
- This lives in the worker engine. It takes effect after the worker engine
  update, and each worker picks it up at its next start, when its settings are
  written.

## Not proven

- That `CLAUDE_CONFIG_DIR` puts `.claude.json` inside that directory. Only the
  home-directory case was measured: no worker sets the variable.
- Which account a running session's limits belong to straight after a switch.
  The account is read from the file at the time of the reading. The file shows
  the latest sign-in, and a session started earlier may still be using its
  previous one.
- The five-hour window was not observed: the account measured has none. Its
  shape comes from Claude's documentation, and the tests cover it.

## Amendment: a phone shows the reading in its System panel (2026-12-15)

The operator, writing from a phone, found nowhere on mobile to see the current
usage. That was the consequence above: a phone layout hides the sidebar header
that carries the chip, and a phone has no hover to open the chip's details.

A phone now shows the reading in the panel its System button opens, beside the
runtime line. It writes out what the chip's details hold: each window's
percentage, when it resets and how long until then, the signed-in account and
plan, and how old the reading is. A window at 75% or more is drawn in the
warning colour, and one at 90% or more in the danger colour, as on the chip.
The panel reads the clock once a minute, so a window leaves at its reset and
the reading's age stays current without a new reading. Wider than a phone, the
panel's copy is hidden and the chip is unchanged.
