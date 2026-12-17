# 0276 — The operator lets some prompts pass

- Status: Accepted
- Date: 2026-12-12
- Decided by: the operator. Asked how long a prompt should wait for them, they
  chose 30 minutes and added: "There should be some prompts in which Scout
  should be able to say yes if it notices it. For instance, read-only functions
  on artifacts should be an easy yes." Asked which, on a second card, they chose
  "Read and list any artifact" and "Let read-only commands pass". That card said
  that the yes comes from a switch they turn on once in Settings with their own
  login, not from Scout or Queen; that anything not chosen still asks and is
  answered no after 30 minutes; that a question is never answered for them; and
  that publishing or changing an artifact always asks.
- Builds on: ADR 0275 (Swarm answers no to a prompt nobody answers), whose mod
  and wait this uses.
- Amends: ADR 0129, whose mod now also answers yes to such a prompt; ADR 0275,
  which says that a yes is always a person's.
- Amended: 2026-12-12, by the section on the reads Claude takes only from a
  person.
- Amended: 2026-12-16, by the section on Claude answering that refusal rather
  than raising it.

## Context

Most of the time workers lose at permission prompts is on one harmless thing.
Measured on one Hive over four and a half days, without questions: 57 prompts to
read or list an artifact held workers for 27 hours, and 10 prompts to run a
command for 0.3 hours. Claude asks when it cannot tell who made an artifact, or
somebody else did, because the page may hold instructions meant for the worker.

The operator wanted Scout and Queen to say yes to these. Both are Claude, and
Claude may not approve a permission prompt for the person it works for.

## Decision

Settings has a card, **Let these pass without asking you**, with one switch for
each kind, both off until the operator turns them on:

- **Reading and listing artifacts**: the Artifact tool with the action `read` or
  `list`, whoever made the page, unless the call saves a copy in a folder it
  names. Every other action, and the tools for an artifact's data and comments,
  still ask.
- **Commands that only read**: a Bash command that Claude's own check holds to be
  read-only. Swarm does not judge that from the text. What such a command would
  show is another matter, and Claude's check does not say. So only a plain one
  passes:
  - it stays in the sandbox;
  - every program it starts is one of a short list that lists, shows or searches
    files, such as `ls`, `cat`, `grep` and `find`;
  - it has no wildcard, bracket, brace, substitution, escape or second line,
    quoted or not;
  - it names no hidden file, environment, password, token or key.

  The last rule alone can be written around, because a wildcard or a program such
  as `xargs` or `sed` can stand in for part of a name. The two before it are what
  make a name spell itself out. `git` is not on the list: in a folder that is not
  the worker's, its settings can start other programs.

A prompt of either kind still asks when a rule, a hook, a setting or a plugin is
what asked. That is somebody's own choice to be asked.

Only the operator's own credential turns a switch. A loopback request, which a
worker could make, is refused.

## How it works

- As Claude is about to ask a person, Swarm's grant mod asks Swarm whether this
  kind passes, and answers the prompt yes if it does. Auto mode has decided
  before that, so nothing it refuses passes here.
- It asks at each prompt, through the engine's helper `provider-prompt-pass`
  with the worker's own credential, one time. Turning a switch off therefore
  holds from the next prompt on. No answer, or any but a plain yes, leaves the
  prompt with a person.
- The wait of ADR 0275 goes on until the call runs. If Claude does not take the
  yes, the dialog stands, the operator is told as for any other prompt, and it
  is answered no in 30 minutes.
- The dialog names no call. Where two open calls would do the same, it passes
  only if both may.
- Swarm is told the tool and its action, never the page or the command. It keeps
  the worker, the kind, the tool and the time for 30 days and 5,000 prompts at
  most. Settings shows how many passed in seven days.

## Alternatives not chosen

- **Allow rules in the worker's settings.** A rule for a tool covers all its
  actions, so it would also let a worker publish and delete. A change would wait
  for each worker's restart.
- **Answering in the check itself, before auto mode decides.** It would also pass
  what auto mode would have refused.
- **Judging from a command's text whether it only reads.** Claude already does
  so to decide what needs no prompt, with a shell parser. A second, weaker
  judgment in Swarm could only be wrong in new ways.
- **Only artifacts the operator lists in Settings.** Offered on the card; they
  chose any.

## Consequences

- A worker reads pages that people outside the Hive wrote without anyone having
  looked at them. Workers already read web pages so, under the same rule: what
  they read is information, not orders.
- The list of names that still ask is a courtesy, not a wall. A worker that can
  run commands can read what its account can read, and most read-only commands
  never asked. It keeps Swarm's yes from being what printed a password.
- A command that searches or compares a whole folder can still show what is in
  its hidden files, and a link with an ordinary name can point to one. The card
  in Settings says the first.
- It may rarely act for commands: ten in four and a half days asked at all, and
  which of them only read was not recorded.
- Schema 266 adds `prompt_pass_settings` and `passed_prompts`.
- It needs the worker engine update, and holds for each worker from its next
  start after it. Codex, Gemini and other workers ask as before.

## Evidence

- The mod as Swarm writes it, run under node: both kinds pass with the switch on,
  and wait for a person with it off. A yes Claude does not take ends in the timed
  no. Twelve prompts that must still ask do, and Swarm is not asked about them,
  among them a publish, a copy saved elsewhere, an ask from a rule, a setting, a
  hook and a plugin, and two open calls of one command of which one leaves the
  sandbox. Taking out any one of four guards fails a test.
- Seven plain commands pass and 51 others ask, each a way to spell or make up a
  private name. Taking out any one of the five rules lets some of them through.
  Of 12,000 random spellings that pass, run in bash beside files with hidden and
  private names, none opened one; of 1,500 that ask, 136 would have.
- Store and API tests on a real SQLite store: nothing passes until its own kind
  is on; off holds from the next prompt; one prompt asked twice counts once; a
  loopback request without the operator's credential changes nothing.
- Real Claude sessions in a scratch folder with the real mod and helper, against
  a stand-in for Swarm that never says yes. Reading and listing an artifact whose
  maker Claude could not check, and `ls /var/log`, each carried Claude's
  read-only mark and no rule, hook or setting; each asked Swarm once as the
  dialog opened; each was answered no when its wait ended.

## Amendment, 2026-12-12: the reads Claude takes only from a person

The first yes Swarm gave, on the day the operator turned the artifact switch
on, was refused. A worker read a public artifact from outside the organization
the session was signed in to. Claude took the yes and looked at the page. It
then answered the worker that a PermissionRequest hook had answered in the
user's place, and that only the user's own approval allows that read. No dialog
stood, so the operator was never asked, and Swarm counted the prompt as passed.

Which reads the switch can pass:

- **Cannot:** a public artifact from outside the signed-in organization. Claude
  takes only the person's own yes for it.
- **Not yet seen either way:** an artifact inside the signed-in organization, or
  one whose maker Claude cannot check. They pass when Claude takes Swarm's yes,
  which nothing has shown yet.

The mod cannot tell these apart when the prompt opens. Claude learns where a
page comes from only when it opens it, and its refusal says the page "turned
out" to be from outside. What would show it: a reason on Claude's own
`tool.check` verdict, or in the dialog, naming a page outside the organization.
The mod could then leave that prompt to the person from the start.

So the mod now does this:

1. When an artifact read Swarm answered yes ends in a refusal or an error, the
   mod adds Swarm's words to what the worker reads. If Claude said only the
   operator's own approval allows it, the worker asks once more.
2. That next prompt for the same page and action is not answered yes, and
   Swarm is not asked. It waits for the operator, with the 30-minute no of ADR
   0275, as any prompt does.
3. The mod remembers the last 32 such reads, for as long as the session lasts.
   A read that failed for another reason, such as a missing page, also asks next
   time, which costs one prompt. Commands are not remembered: one that only
   reads fails whenever it finds nothing.
4. Swarm still records a yes when it gives one, so Settings now says how many
   prompts Swarm said yes to, including any Claude then refused, rather than how
   many passed.

Evidence: `the_grant_mod_asks_the_operator_next_time_for_a_read_whose_yes_did_not_go_through`
runs the mod under node. Claude takes the yes and the tool refuses the read.
The worker reads Claude's words and then Swarm's. The next prompt for that page
waits for a person and ends in the timed no, and Swarm is not asked. Another
page still passes. A yes that Claude ignores, with its dialog left standing,
still ends in the timed no alone. `claude plugin validate` and `tsc` against
the plugin API's types pass on the changed mod.

## Amendment, 2026-12-16: Claude answers the refusal

The section above rested on an assumption listed under Not proven: that the
refusal reaches the mod as an error or a deny. It does not. On 2026-12-16 a
worker read a public artifact from outside the organization twice, and both
reads were refused after Swarm's yes. The operator saw it in the worker's
terminal. A second worker read the same page and got Claude's refusal as an
ordinary answer: "this turned out to be a public artifact from outside your
organization, and a PermissionRequest hook answered the permission prompt in
the user's place; only the user's own approval allows this read — nothing was
returned; do not retry it here". Its mod carried the refused-read memory, and
no Swarm words followed the refusal. So the mod saw a read that went through,
remembered nothing, and answered the next prompt for that page yes as well.
Every try ended the same way, and the operator was never asked.

The operator chose to have the mod know the refusal by its words:

- After Swarm's yes, a read counts as not taken when Claude refuses it, raises
  an error, or answers with its words that only the user's own approval allows
  the read, or that a hook answered in the user's place.
- Such a read is remembered, as before, and the worker reads Swarm's words
  after Claude's. They now also say that Claude's "do not retry" assumes Swarm
  would answer again, which it will not for that page. The next prompt for it
  waits for the operator.

Matching Claude's words fails quietly if Claude rewords the refusal. Then the
mod behaves as before this amendment. A page that went through and happens to
hold those words costs one prompt to the operator next time.

Evidence: `the_grant_mod_asks_the_operator_next_time_for_a_read_whose_yes_did_not_go_through`
now also drives a refusal Claude answers rather than raises, in its words. The
read is not taken, and the next prompt for that page waits for a person. With
the words check removed, it fails. `tsc` against the plugin API's types passes
on the changed mod and fails on a wrong type in the new check.

## Amendment, 2026-12-17: artifact reads always ask

The switch for reading and listing artifacts is gone. An artifact prompt now
waits for the operator, as any other prompt does, and Swarm never answers it
yes.

Why:

- From 2026-12-12 to 2026-12-17 Swarm answered 53 artifact prompts yes: 32
  reads and 21 lists. Swarm keeps no record of which ones Claude then took.
  Every one seen, in a terminal or in a worker's report, was refused, and none
  has been seen to go through.
- The memory of refused pages above only moved the refusal along. On
  2026-12-17 the operator approved one worker's read at 13:40Z. At 13:41Z that
  worker listed three pages of the same kind, and Swarm answered each list yes,
  because the memory keyed a page by its action as well as its address. Claude
  refused all three before the operator was asked. Every new page, action or
  session pays one refused try, and the operator's prompt comes later.
- Asked how Swarm should handle these, the operator wrote: "Drop the hook
  because that will never work." They also asked whether Swarm could put an
  approval into the worker in their place. It will not. Claude keeps these
  reads for the person's own yes, and faking that yes would defeat the one check
  meant to be them.

What changed:

- `PromptPassKind` has one kind, read-only commands. "Artifact (read)" and
  "Artifact (list)" are of no kind, so Swarm's route answers them no whatever is
  stored. This holds as soon as the API runs it, for engines that still carry
  the older mod too: that mod asks Swarm before it says yes.
- An `artifact_reads` row a Hive stored stays in `prompt_pass_settings` and
  counts for nothing. No migration removes it, and setting it answers 404.
- The grant mod no longer offers an artifact read for a yes, and its memory of
  refused pages and the words it added are gone. That part takes effect with
  the worker engine update.
- Settings shows the commands switch alone and says that reading or listing an
  artifact always asks.

Evidence: `the_grant_mod_leaves_every_artifact_prompt_to_a_person` runs the mod
under node with the switch on and Claude saying each call only reads. A read,
a list, a publish, an artifact with no action, a read saved elsewhere and an
`ArtifactData` list each wait for the person, and Swarm is not asked whether
they may pass. `a_stored_artifact_switch_lets_nothing_pass` stores the old
switch turned on, and neither a read nor a list passes. The route test answers
both no with the commands switch on.

## Not proven

- Whether Claude would take a yes from Swarm for an artifact inside the
  signed-in organization. It is no longer asked.
