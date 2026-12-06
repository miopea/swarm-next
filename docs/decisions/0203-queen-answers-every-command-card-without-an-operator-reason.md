# 0203 — Queen answers every command card without an operator reason

- Status: Accepted
- Date: 2026-12-06
- Decided by: the operator, on 2026-12-06, in a command-card interview. They
  said: "I get prompted to approve a lot of commands I just approve
  automatically." Their answers:
  - Production data writes: "Queen, if guarded+undoable".
  - The four operator-only reasons all stay the operator's, with narrowed
    wording: "Credentials stay mine", "People's access stays mine",
    "Irreversible deletes stay mine", "Spend over $25 stays mine".
  - Servers and network: "Queen, in a stated window".
  - Default: "Queen (Recommended)", offered as "Queen grants or refuses it;
    she hands it to you only when she is unsure, and says why in one line."
  - Deploys Queen names: "Yes, no card (Recommended)", offered as "Queen names
    the deploy on the task; Swarm lets that one exact workflow command run once
    in that worker's session. Slot swaps and migrations still go through a
    card."
- Confirmed by: the operator, the same evening, on a decision card that
  summarised the answers above. The interview ran at a worker's prompt, which
  Swarm does not record as the operator's own words, so the card is the
  ruling of record. They chose "Confirm as written".
- Amends:
  - ADR 0158. Queen's judgment covers every card that names no operator
    reason, and the four reasons are narrowed.
  - ADR 0165. Its two kinds are no longer the only production work Queen may
    grant.
  - ADR 0131 and ADR 0141. Queen's release instruction can name the exact
    merge or deploy command it needs.

## Context

Measured read-only on this Hive over the fourteen days to 2026-12-06:

- There were 1,048 command cards. The operator allowed 591 of the 593 they
  answered, at a median wait of 10.9 minutes and a 90th percentile of 107.
  Workers waited about 500 hours on the operator.
- Queen granted 403 cards. She handed 414 others to the operator although
  their workers named none of the operator's reasons. Her reasons were mostly
  the limit ADR 0165 set: production data writes (92), slot swaps (79),
  migrations (60), production content that was not translation or navigation
  (57), and scripts missing a guard (56).
- About 220 cards were a merge, a `gh workflow run` or a release script, most
  of them Queen's own release instruction (ADR 0131) that auto mode refused.
  The operator answered most of them.

## Decision

1. **Queen answers every card that names none of the operator's reasons.**
   She grants it when it carries out work she reviewed on its task and does
   no more than that needs. That includes:
   - a staging deploy;
   - a production release or slot swap with no migration;
   - an additive migration that only creates tables, columns or indexes;
   - a production data write that is bounded (named records or keys, or a
     count its script checks) and saves what it overwrites so it can be put
     back;
   - an app's own scopes or container access;
   - a delete that saves an undo;
   - a restart or settings change on a production server or device, in the
     window its task names, that can be put back;
   - a read-only check off production through a sanctioned agent-session grant
     (ADR 0165).
2. **The operator keeps these kinds.** Queen hands them on with her reason in
   one line, whatever the worker said:
   - credentials: setting, rotating, revoking or exposing a secret, key or
     token;
   - a person's access: a licence, a role, a conditional access policy or an
     account;
   - a delete that cannot be restored;
   - anything that may cost more than $25;
   - a write with no undo;
   - anything that emails or messages people;
   - a migration that alters, drops, rewrites or backfills;
   - whatever Queen is unsure of.
   A guard she cannot find in the script, such as the record that undoes a
   write, makes the card the operator's.
3. **The four reasons a worker names keep their names, with narrowed
   meanings.** `permissions` is a change to a person's access; an app's own
   scope is not it. `irreversible_delete` covers a delete or overwrite that
   cannot be put back; one whose script saves what it removes is not it.
   `credentials` and `spend_over_25_usd` are unchanged.
4. **Queen's GO can name its exact command.** `swarm_message_worker` takes
   `allow_command` with her release instruction. Swarm adds the command to her
   message and records it with the message in one transaction. The task's
   worker may then run exactly that text once in the session that was open
   when she sent it. Its grant mod spends it as it spends a granted card's
   grant (ADR 0129), so no card is raised.
   - Only two shapes are accepted, read word by word:
     - `gh pr merge <number>` with one of `--merge`, `--squash` or
       `--rebase`, and `--match-head-commit` with the head's full SHA.
       `--repo` and `--delete-branch` are allowed; `--admin` and `--auto` are
       not.
     - `gh workflow run <workflow>`, with only `--ref`, `--repo` and `-f` or
       `-F` fields.
   - The command is one line, with single spaces and no quotes or shell
     characters, so the match is exact.
   - It is refused while the operator does not let Queen grant command cards,
     and while the worker has no open session.
   - It ends with its task or that session, like a card's grant.
   - It is never the operator's own decision. A merge of a pull request the
     merging account did not open in its own public repository still runs
     only on the operator's grant (ADR 0179).
5. **Slot swaps and migrations still go through a card.** A workflow's text
   does not show whether it swaps a slot or migrates. Queen's guidance tells
   her not to name such a deploy in `allow_command`. Its card is hers to
   answer under 1 and 2.

## Consequences

- Most of the 414 cards Queen handed on, and most merge and deploy cards, no
  longer reach the operator. What does reach them is one of the kinds in 2.
- Branch protection and other security settings are no longer named among the
  operator's reasons. They are not a person's access, so they come to Queen,
  who hands one on when she is unsure.
- The rule is still Queen's judgment for everything outside the four reasons
  a worker names. Swarm enforces the reasons, the GO's command shapes, and
  the ADR 0179 merge rule.
- Schema 239 adds `queen_go_commands`. There is no domain change, so the
  worker engine build is unchanged. Tool surface revision 50.
- The operator's settings page says what still comes to them.
- Measured after release: over a week, every card that reaches the operator is
  one of the kinds in 2, with its wait, and no card Queen granted falls in
  one of them.
