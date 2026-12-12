# 0268 — A board read says nothing twice, and says what it left out

- Status: Accepted
- Date: 2026-12-12
- Amends:
  - ADR 0143 and ADR 0145: a brief entry gives a task's wait or its note, not
    both, and names only the prerequisites not yet met;
  - ADR 0147: the closed index no longer carries a time for each entry. It
    stays at the 20 the operator chose, newest first.
- Keeps: ADR 0147's pages, their size and what `next_page` means.

## Context

Text a tool returns stays in an agent's conversation, and is read again on every
later turn until the conversation is compacted. So a large reply is paid for many
times.

Over one week on one Hive, Swarm's tools returned about 317 million characters,
more than every file read together. Two tools made more than half of it:
`swarm_read_task_history` 38% and `swarm_list_tasks` 18%.

What those replies were made of, measured over Queen's from 2026-12-09 to
2026-12-12: 1,203 histories and 51 listings, 20.7 million characters.

| In a history | Share |
| --- | --- |
| Messages | 30% |
| The task, more than half of it the description | 27% |
| Events | 26% |
| The same three explanations, on every read | 13% |
| Evidence and the rest | 4% |

Inside those, about a twelfth was fields that were null or empty, and a tenth was
delivered messages older than the number of entries the caller had asked for. The
`limit` argument cut events only, and 813 of the reads had passed one.

**The obvious fix would not have helped.** The task suggested returning only what
changed since the reader's last read. Queen's conversation is compacted after each
of her runs, so she almost never holds an earlier copy: it would have saved about
2% for her and 4% for a worker measured the same way. It would also have needed
Swarm to know what a conversation still holds, which it cannot see.

## Decision

1. **An explanation is in the tool's description, once.** What each part of a
   reply means was repeated on every reply. An agent already has the description
   when it calls the tool.
2. **A field that is not there is empty or false.** Null and empty fields are left
   out, and the description says so. A field whose absence could mean two things
   keeps its value: `truncated` and `reached_the_current_session` are always
   there.
3. **A value that only repeats another is left out.** A message or event by the
   task's own worker does not repeat that worker's id. A delivered message does
   not carry the ids Queen reconciles an uncertain one by. A delivery that arrived
   is the ordinary case, so only another state is named.
4. **`limit` applies to messages too.** Every older message that is not delivered
   stays, and so does the one a returned review asks to have answered. Without a
   limit every message is there.
5. **Anything else left out is counted.** `left_out` says how many older messages
   are missing, whether older events are, and how to read them. When it is not
   there, every event and message is.
6. **A brief entry gives a blocked task's wait, or its note.** The wait says what
   is needed, from whom and by when. The note stays where there is no wait.
   Prerequisites that are met are a number. One that was given up still holds its
   task, so it is named with the open ones.
7. **No reply depends on an earlier one.** Swarm keeps no record of what a session
   has read. So the first read after a compaction is as full as any other.

Nothing here shortens a description, an amendment, a handoff note or a message
body. What is left is nearly all people's and agents' own words, and Queen's
approvals depend on reading them whole.

## Consequences

- The same calls, made again with these rules, return a third less: Queen's
  histories from 18.8 to 12.4 million characters and her listings from 1.9 to 1.4.
- **This is an estimate until it is read back.** It holds the calls still. A
  reader who needs an older message asks again, so the number of calls is measured
  with the characters.
- Other workers' own conversations were not read. The shares above are Queen's and
  one worker's.
- A session that connected before this has the older description, which explains
  less about a field that is missing. The tool surface revision says so, and the
  replies still name what they leave out.
- `swarm_list_decisions`, a twelfth of the week's text, is unchanged.

## Alternatives considered

- **Only what is new since the last read.** Rejected above.
- **Let the caller name the parts it wants.** A caller that asks for the evidence
  and not the handoff has a partial history and chose it blind. The two parts
  worth leaving out are the ones decided here.
- **A shorter default for events.** Most calls already pass a limit, so it would
  move little and make the rest read twice.
- **Ten closed tasks instead of 20.** The operator chose 20 for ADR 0147.
