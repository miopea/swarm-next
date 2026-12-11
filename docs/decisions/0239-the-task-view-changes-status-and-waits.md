# 0239 — The task view changes a task's status and what it waits on

- Status: Accepted
- Date: 2026-12-09

## Context

The operator opened a Scheduled task to take it off its date and found no way
to. The task view edits the title, brief, instruction and priority. Changing
state happened only through the buttons on a card, and those offer the one or
two moves the card thinks likely: Mark ready on a Draft, Accept or Return on a
Review. A Scheduled task's card offers none, so the board could show a task
waiting on a date and give the operator no way to bring it back early, move
the date, or say it now waits on someone.

The store already accepts each move from the operator. `TaskState::can_transition_to`
is the lifecycle, and the operator transition path checks it, records the
operator as the actor, and asks for evidence before Completed. What was
missing is a view that offers all of it. Changing a wait in place was missing
in the store too: the only way to change what a Blocked task waits on was to
move it out of Blocked and back, which wakes its worker in between.

## Decision

The task view has a Status section between the summary and the brief. Change
status opens a form there, and while it is open the brief and its Save button
step aside, so a change chosen in the form cannot be taken as saved by Save.
Close and Escape leave the form before they leave the task.

The form offers every move the task's state allows, in lifecycle order, and on
a Blocked task "Change what it waits on" first. The moves come from the
server: `TaskState::moves` lists the states `can_transition_to` accepts, and
`GET /api/v1/tasks/moves` serves them for every state with the range a wait's
time must fall in. The view reads them when the operator asks to change
something, not when it opens.

- **A move** goes through the operator transition path, the same as a card's
  buttons, with an optional note kept in the history. Completed asks for its
  evidence.
- **Blocked, or a changed wait,** names what it waits on in the lines the store
  already reads: a date ("Blocked until:"), someone off the board ("Waiting
  on:", "Needs:", "Recheck:"), or Queen ("Waiting on:" Queen with "Needs:").
  The view writes the lines; the store parses and checks them, so the rules
  for a wait stay in one place.
- **A changed wait** is `PUT /api/v1/tasks/{id}/wait`. The store replaces the
  wait on the task's current block, sets the date the board sorts by, and
  records a note with the operator as actor. The task stays Blocked, so its
  worker is not woken. A task that is not Blocked, or a note that names no
  wait, is refused with the reason, and the view shows that reason with what
  the operator typed still in place.

A move that takes the task to another tab keeps the view open: the board
builds its rows from the task's new tab in the same render, so the card under
the view is not unmounted on the way.

## Rejected

- **A state picker that lists every state.** Most would be refused, and the
  operator would learn the lifecycle from the refusals.
- **The lifecycle copied into the web app.** Two copies of one rule drift. The
  moves endpoint is one read per opened form.
- **Changing a wait by moving out of Blocked and back.** It wakes the worker
  for nothing, and it starts a new block, which resets everything keyed on the
  block.
- **Waits on a task, a decision or the operator from this form.** A task wait
  is a prerequisite link, a decision wait comes with its card, and an operator
  action is something a worker asks of the operator. None is the operator's
  to write about themselves.

## Consequences

- Each move and each changed wait is in the task's history with the operator
  as actor.
- Changing an outside wait drops the silent-Recheck item on the old wait
  (ADR 0221), because the item belongs to that wait. The count starts again
  on the new one.
- ADR 0223's check on date holds applies to workers only, so the operator's
  own date needs no cited source.
- The card's buttons are unchanged. They stay the quick path for the common
  move.

## Not proven

Covered by store, API and web tests, and seen in the development harness at
desktop and phone widths, light and dark. Live proof awaits a reload.

## Amendment: the opened row edits in place (2026-12-11)

The operator asked to edit a task from its row on the Tasks page without
opening it. Several Scheduled tasks carried dates they wanted to move, and
each move took five steps: Edit, Change status, "Change what it waits on",
the date, then "Change the wait". All of that happened in a dialog that hid
the rest of the task.

The row the operator opens on the board now edits in place:

- **Its status section** sits where the card's title was, since the row
  above already shows the title. It is the same section the full view has,
  with every move the state allows and the wait editor.
- **A date wait** shows its date in a "Comes back on" field, with Change
  date beside it. Changing it is one step. It sends the same "Blocked
  until:" wait change the form sends, so the store checks it the same way
  and its refusal is shown in its own words. Mark ready, already on the
  card, clears the date. Because the date sits in its own field, the card
  no longer repeats it as a line of text. A Check's line still shows.
- **Its fields** are title, brief, "How to approach this" and priority,
  spanning the card beneath. They show the task as the board last read it,
  so a refresh is seen at once. The first edit takes a draft, which a
  refresh does not overwrite. Save and Discard appear only while the draft
  differs from the task. Saving uses the same update as the full view.
- **The full view** is one click away, as Full view, for images,
  attachments, the source description and removal. While it is open, the
  row's own editors step aside, so nothing is edited twice. While the
  status form is open, the fields step aside too, as in the full view.

Cards listed whole, such as Completed work and work waiting on evidence,
are unchanged.

The worker picker was already in the row, so it is not part of this change.
Seen in the harness at 1440, 900 and 390 pixels wide, with no sideways
scroll on a phone. Live proof awaits a reload.
