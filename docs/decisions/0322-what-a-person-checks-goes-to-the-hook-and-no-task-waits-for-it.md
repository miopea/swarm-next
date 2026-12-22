# 0322 — What a person checks goes to the hook, and no task waits for it

- Status: Accepted
- Date: 2026-12-19
- Asked for by: the operator, who was asked whether an outside proof board
  should keep itself current. Their answers: add new entries "Yes, add them
  itself"; close tasks "Yes, close them itself", only when the build is live
  and a person's look is all that is left; set a fixed report live, yes.
- Relates to: ADR 0317 (the hook), ADR 0222 (Check tasks), ADR 0266 (steps
  left after a release), ADR 0213 (what completes a task).

## Context

A team checks finished work on a board outside Swarm. Since ADR 0317 a hook
moves an entry that is already there to "ready to check" when its task ships.
Nothing added one. A build nobody had filed an entry for reached production
and no tester heard of it, unless an agent compared the two lists later and
filed it on a command card.

The other half was on Swarm's own board. Work that only needed a person's look
was blocked on "a proofer", or was left as a step that became a task of its
own. In the 7 days before this, one team filed 284 steps left after a release,
and 78 named people checking something. A worker cannot do that work, and the
entry on the team's board already held it.

Four cases shaped the rules:

- A report a tester had answered "still wrong" was about to be set fixed
  again, because its old task's deployment was read as a new fix.
- A report needed two sites, and only one had shipped.
- An entry naming a task blocked on that same entry never became ready.
- A task that read like a plain look was also what another release waited for.

## Decision

1. **A handoff says what a person checks.** Its note carries a block: what
   changed, the page, what to do, what shows it is right, who signs in, and
   the design it follows when there is one. Or it says in one line that nobody
   has anything to check, and why. An entry that holds an email address or
   lacks a part is refused.

2. **It is asked only where a hook files it.** A hook in
   deployment-hooks.json says `"proof_entries": true`. In its folder, a
   worker's move to Review with neither the block nor the line is refused with
   the form. The worker's own listing shows the form while the task is Active,
   so it is read before it is needed. A Check, a handoff that splits its task,
   and a task that has already answered owe nothing. Everywhere else nothing
   changes.

3. **The hook files the entry and names it.** It is given the block as JSON.
   It prints `proof-entry: <key>` for the entry that now names the task, one it
   added or one that already covered the page and change. Swarm keeps the key,
   and the task's history always says it. A hook that was given an entry and
   names none has failed, and is tried again. After the usual three tries it
   is tried every hour for a day, because the task may be closed by then, and
   nobody reads the history of a closed task. The history says both. Recording
   the same deployment again, or handing the task in again, starts over.

4. **Code goes up with its production deployment.** That is the run of ADR
   0317. An entry can come after that run, on a task handed back and in again
   or as a step on the same record made again, and then it runs again. It is
   rare, 1 of 1,320 production records in 14 days, but the entry would be lost
   without a word. If such a task closes another way, such as by a release tag, its
   history says the entry waits for a production deployment to be recorded.
   Sending people to a page the change is not on is worse than a late entry.

5. **Work that built nothing goes up before it closes.** It has no deployment
   to wait for, so Swarm runs the hook when the task would close by itself, and
   closes it once the entry is confirmed, naming the entry. If the hook fails,
   the task stays in Review with the reason on it.

6. **A task another task waits on is not closed on its entry.** The other task
   may need the answer, not the entry that asks for it. That is an open task
   linked to this one, or one whose description, amendments or latest block
   name its id, because the gate in the fourth case was only ever written in
   words. Swarm says so once, and Queen decides. Code that shipped still closes
   at once, before its entry is confirmed: what waited on it waited for it to
   ship, and a hook that is down would otherwise hold all of it.

7. **Nothing waits on the people who check.** In such a folder, a worker's
   block that waits for people to check is refused, and so are a Check line and
   a step left after a release that ask for it. Each refusal gives the form.
   Such a step written as the block becomes the released task's entry, and
   files no task. Work that cannot go on without the answer says so: "Not for
   the proof board: <why a task has to hold it>".

The rules about reports, sites and entries that are already there belong to
the team's own hook, outside this repository.

### A board may name its repositories (December 22)

`"proof_entries": true` covered every folder under the hook's. Four entries
came from repositories with no site, such as cameras and a CRM, and testers
who could not open them saw them on a website's list. The hook could only file
an entry or fail.

So `proof_entries` may also be a list of folder names. Swarm treats a folder
that is not named as one with no board: nothing is asked and a check may hold
the task. One thing differs. A handoff that carries an entry there is refused
with the reason, because its author expects somebody to read it. The list
names what is on the board, not what is off it, so a repository nobody thought
of is told so instead of landing on some site's list.

## Consequences

- Whether a wait names people checking is read from its words: "a proofer", or
  somebody such as "a person" or "her phone" beside a word for checking.
  "Look" alone is not one: workers do many signed-in looks themselves. A need
  that asks for an answer is a question, and one the operator is asked to do
  is theirs, so neither counts. A wait worded another way still becomes a
  blocked task, and a wrong refusal costs the "Not for the proof board:" line.
- Queen may still block a task on somebody's check. Only a worker's is refused.
- A task handed back with new code after it shipped puts its entry up at the
  handoff, before the new code ships: its earlier deployment is what Swarm
  knows.
- A task named in passing in another's description also stays with Queen. Of
  196 open tasks with no commits in one team's folders, 12 were named that way.
- No name or phone number is looked for in an entry. The form asks for none.
- A task has one entry. A second step that people check is refused while the
  first differs, so it cannot be lost in silence.
- An entry still on no board after a day is told only in the task's history.
- A hooks file with `proof_entries` is not read by a build older than this
  one, which holds every run until the field is gone. Set it after installing.
- Schema 277 adds `task_proof_entries` and lets a hook run have no deployment.
  No agent tool or its description changes. No change to the worker engine
  build.

## What it was weighed against

- **Swarm writing to the board itself.** One organization's address, key and
  rules would be in a public product. ADR 0317 settled that.
- **Asking every folder.** Most have no such board, and the block would reach
  nobody.
- **Letting the hook read the handoff's text.** Nothing could refuse a handoff
  without one, and the hook would guess at a page from prose.
- **A field on the transition tool.** Every worker would carry it in its tool
  list, for the few folders with a board.

## Removal condition

Remove it if no hook sets `proof_entries` for 90 days.

## Check

Over 7 days of a development Hive with such a hook, in its folder: tasks whose
whole production deployment was recorded after the hook was set and whose
handoff carried an entry. Pass when at least 9 of 10 have the entry's key, and
no task that built nothing closed on its entry while an open task was linked to
it as waiting. An unseen case is dropped.
