# ADR 0081: Reassess a block without restarting work

Status: Accepted under the operator's September 6 dependency-cleanup direction.

Queen may correct the current reason and explicit not-before date of an already
Blocked local task through a dedicated application command. This is not a
Blocked-to-Blocked lifecycle transition, assignment, wake, briefing, dependency
edit, approval or resumption. Ordinary transitions remain unchanged.

The command requires the latest observed task activity sequence, a concise
current reason, and the evidence used to reassess it. A future not-before date
must represent a verified external window or existing operator instruction,
never a cooldown invented to hide routing debt. No date means the reason is
corrected but Queen still owns reassessment unless a real prerequisite or
pending decision determines another owner. Indefinite prose does not become a
machine-recognized hold merely by being rewritten.

Persistence checks local ownership, Queen/operator authority, Blocked state and
the observed sequence atomically. A saved identical retry is idempotent; a changed
or stale request conflicts. The latest concise reason is projected while the
original note and every reassessment remain in history. Reassessment is anchored
to its exact entry into Blocked; leaving/reentering Blocked cannot reuse an old
reason or date. No worker/session lifecycle or transport queue is touched.

Dependency cleanup still uses ADR 0076's verified explicit edges. Queen must read
the referenced tasks before linking them and follow the chain to movable work.
An elapsed date returns verification ownership to Queen, never auto-starts work.
This command supplies a missing repair capability, not proof that Queen used it
or that no-action review coverage is enforced. Those remain live acceptance work.

## September 9: connect the command to recurring guidance

Live task records still contained future calendar dates only in blocked prose,
with no `blocked_until`, while Queen repeatedly recorded external-condition
assessments. The shared block-recovery instructions named dependency and decision
commands but omitted this command. Both the standing brief and every recurring
delivery now name `swarm_reassess_task_block`, the latest activity fence, evidence
and `not_before`. The same guidance is returned by coordination attention.

This does not parse prose into dates, invent a time zone, schedule a cooldown or
change any task automatically. Queen must verify the source and record the hold
explicitly. Expiry still returns verification to Queen, not execution authority.
Tests establish instruction delivery; live structural scheduling and eventual
reassessment remain separate acceptance evidence.

## December 26: the later of the hold and the Recheck governs

A block that waits on an outside party, or on a date, also has a time of its own
(ADR 0119), and a worker can set it at most 30 days ahead. Queen held a task until
2027-07-01 on the operator's answer. The hold was recorded, but only the wait's own
time was read, so the task came back on 2026-12-26 at its worker's older Recheck and
Swarm started it. A second task had the same two times.

A task now comes back at the later of the two. The board shows that time, and Swarm's
alarms read it too. Both times are kept, so clearing the hold with a null
`not_before` leaves the Recheck as it was. If that Recheck has already passed, the task
comes back for it. A hold earlier than the Recheck changes nothing: it says "not
before", not "come back at".

An operator's answer for a party that has gone silent (ADR 0221) still brings the task
back at once, and ends the hold. Waits on another task, a decision, Queen or an
operator action have no time of their own, and are unchanged.

Overwriting the Recheck with the hold was considered. It would lose the Recheck when
the hold is cleared, and would leave the tasks already held as they were.
