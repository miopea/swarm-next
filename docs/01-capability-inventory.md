# Capability inventory

Status: **M0 draft recommendation**

## September 11 Apiary maturity update

ADR0097 supersedes the older Jira-required enrollment direction: Swarm shared
tasks are baseline and Jira is optional. Membership-only signed joins and
shared-task reconciliation pass isolated HTTP acceptance without Jira. Apiary
management now stays on the Apiary page; Settings starts enrollment and links
existing members back there. Member setup shows optional integration steps.
For new invitations, submit-once / Keeper-approves enrollment is implemented and
deployed. The member-side journal preserves pre-submission consent and progress
across restarts with bounded storage and cancellation guards. Automatic runtime
joining and the simplified UI pass isolated HTTP/component tests, including
receipt recovery with Keeper offline. Live Edge acceptance reached the single
Keeper approval for a fictional no-Jira member; that production membership grant
remains operator-gated, so final automatic/browser-closed completion is not claimed.
Existing WSL membership, directory/rename convergence, shared-task arrival and
closed-history presentation were verified without removal/rejoining. Detailed
receipts and remaining gates are in the [acceptance ledger](92-maturity-acceptance-ledger.md);
these supersede older chronological deployment checkpoints.
Keeper settings distribution, complete managed-authority controls and live
browser acceptance remain unfinished; do not mark the overall Apiary capability
complete. Existing Jira source-of-truth and credential boundaries remain intact.

This inventory is intentionally organized around outcomes rather than legacy
modules. Decisions are provisional until reviewed with the primary operator.

Decision meanings:

- **Keep**: preserve the outcome with minimal product change.
- **Redesign**: preserve the value through a new model or interaction.
- **Merge**: absorb the outcome into a clearer capability.
- **Remove**: do not implement in Swarm.
- **Investigate**: usage or value needs more evidence.

## Product center

| Capability | Decision | Rationale and intended direction |
|---|---|---|
| Persistent agent terminals | Redesign | Core value. Server-owned terminal sessions with sequence-based attach, bounded history, explicit color capabilities, desktop paste, and private bounded image attachments. |
| Worker launch and lifecycle | Redesign | Core value. Immutable worker-session identity plus separate durable provider-conversation identity; a never-launched Claude profile opens its preassigned identity as New exactly once, then later sessions Resume it. The durable named repository roster has bounded recursive path completion, direct canonical path entry, explicit ordering, lifecycle, and recovery. A managed sleeping Scout is pinned after Queen for deliberate cross-repository work while retaining ordinary worker authority; exact existing Project Root identities migrate in place without losing conversation or history. Preview-first Legacy migration imports selected repository workers as sleeping durable profiles, preserves name/path/description/provider/order, refuses Queen/Scout duplication, and can optionally resume the exact matching local Claude or Codex conversation on first wake. It never imports a running process, transcript or terminal history, credentials, identity files, groups, or approval rules. Queen alone moves onto a new conversation about once a week, so her conversation file stops growing: at a start that is already happening, once a week has passed since a rotation began her pinned conversation (or none did), Swarm pins a new id and forks her conversation into it, and the old file is no longer written. It waits while an automation run that reached her is unfinished or a Steward takeover is active, and resumes her as before on an engine older than protocol 19 or on any refusal. Her brief says carried context is a pointer, not authority (ADR 0160). Not yet observed on a Hive. |
| Multi-worker control room | Redesign | Core value. React workspace with instant switching and stable retained sessions. |
| Repository discovery settings | Implemented; live acceptance pending | Operator-managed additional trusted folders, durable revision-checked saves, Hive-local home shorthand, bounded discovery and unavailable-folder recovery. Installation roots stay separate; existing workers and files are unchanged by removal. ADR0098. |
| Task board | Redesign | Preserve work management while simplifying task types, transitions, and presentation. ADR 0211 makes the Tasks page a tab per state, with counts, over one compact list. A row says the repository, how long the task has been in its state, and what it waits on. Each tab has its own order, five more filters narrow it, and the tab, order, filters and open card are kept in the address. ADR 0219 adds a Waiting on others tab after Scheduled. |
| Task assignment | Redesign | Preserve manual and assisted assignment; separate recommendations from execution policy. |
| Task history and audit | Keep | Implemented as bounded, durable per-task events plus a quiet operator Activity view with task search and progress, assignment, and change filters. It excludes terminal output and transport noise. |
| Direct terminal input | Keep | Essential, with explicit input ownership, stale-session protection, provider-prompt guards, and content-free actor/shape attribution at the terminal-host write boundary. Typed content and terminal output never enter that audit. Maturity ADR 0062 adds a tested generation-bound domain model, engine effect guard, protocol-11 commands, and v4 API adapter with ordered activity projection, and browser Resume Here control. Local disposable-PTY and persistence checks cover the foundations; browser refusal of legacy grants, passive-view input/resize gates, and async-fit ownership guards are locally tested. Full device and rolling-update acceptance remain pending. A terminal that stops reading its input holds up only itself: each session orders its own writes and hook reports, its own thread writes its input, a caller waits at most two seconds before a write is acknowledged and finished in order, input behind an unfinished write is refused with nothing written (`terminal_input_pending`), and a stop releases a write its program will never read (ADR 0215). Proven by a pseudo-terminal test and its ablations; not yet observed on a Hive, where it needs the worker engine update. |
| Groups and bulk worker actions | Investigate | Likely useful, but validate actual use and whether workspace selection replaces groups. |
| Worker routing descriptions | Redesign | Implemented as operator-reviewed Hive metadata for Queen routing, distinct from provider memory and project instructions. Swarm can draft locally from bounded README/manifest metadata or optionally improve that packet with one tool-free, non-persistent, budget-capped Claude turn; neither path saves without operator review. |

## Automation and orchestration

| Capability | Decision | Rationale and intended direction |
|---|---|---|
| Routine approval drones | Remove | Provider-native permissions own provider tool approval. Keep only typed Swarm-level operator decisions. |
| Approved commands | Redesign | A worker denied a command asks for that exact text; the request offers only Swarm's grant button, and the card shows the command, plus the script it runs and that script's sha256. Pressing it lets the worker run exactly that text once, in the session that asked, while the task is on the board and the script is unchanged, through a Swarm-owned Claude mod's `tool.check` (ADR 0129). The resolution tells the worker whether its command was granted. When auto mode refuses a command after the operator approved something on the worker's task, the mod reports it and Swarm files that request itself, bound to the folder it was refused in, at most three waiting per worker, and the worker reads beside the refusal to wait for it (ADR 0130). A command card is refused on closed work and comes down when its task closes or its session ends, so the operator never presses Allow on a card that cannot grant (ADR 0148). The card keeps the script's text from the read that took its hash, at most 64 KiB, or says why it kept none (a line that looks like a secret, by line and kind, never the value); the operator reads it on the card and Queen in her card list, and an Allow, the operator's or Queen's, is refused when the script changed since filing (ADR 0187). Claude workers only; live acceptance needs the worker engine update. |
| Worker activity and attention | Redesign | Implemented from the bounded host-owned terminal surface: Sleeping is unloaded, Resting is live and idle, Buzzing is active or conservatively unknown, and operator decisions are explicit. Provider classifiers and content-free state-change events keep the roster authoritative without browser polling; the browser-owned feed settles worker/task-only bursts for 250 ms before one authoritative snapshot while action and safety events remain immediate (ADR 0071). An open provider selection or confirmation prompt is also an input authority boundary: unrelated automation refuses without losing its intended message, while any authorized answer binds to the exact current prompt and requires read-back. Since ADR 0123 Claude workers also report their own turns through hooks (prompt taken, turn ended or failed, question or permission waiting, auto-mode refusal); an open turn reads as working on a screen that looks idle, Claude's own end-of-turn or interrupt line over the prompt or a quiet minute closes a turn no hook closed, shells are counted from Claude's list after a finished turn, and a turn that died on an API error shows as Blocked with its cause. Live acceptance needs the worker engine update. ADR 0206 puts a worker stopped at a permission dialog in Needs you: the engine reads the dialog's tool by name from Claude's `PermissionRequest` hook, never its input, each look at the live sessions records the wait once per worker, and Needs you shows one card per worker naming the tool, pushed like any item (schema 241). Each prompt a look sees end is kept with its tool, worker, and the looks that saw it open and closed, for 30 days and at most 2,000 rows, so prompts can be counted afterwards; one answered before the next look leaves no row (ADR 0218, schema 247). Covered by engine, storage, API and web tests; live proof needs the worker engine update. ADR 0220 makes the line under a running worker's name say what it is doing: its Active task, "Asking you:" with the prompt's tool or its question, "Working with no task Active" flagged, or when its next task is back. It is the same on the desktop roster and the phone picker. Covered by web tests and seen in the harness at three widths and in dark mode; live proof awaits a reload. |
| Crash/revival automation | Redesign | Becomes worker lifecycle recovery, not a drone. |
| Host pressure management | Redesign | Observation-first API and terminal-host memory evidence now has explicit thresholds and operator visibility; automated recovery waits for soak evidence and a safe target. |
| Context-pressure handling | Investigate | Reassess against current provider compaction and context-management capabilities. |
| Completion verification | Redesign | Supported routine evidence is settled by the coordinator without mandatory Queen approval; exceptions retain Queen/operator judgment. Automatic settlement of nothing-built work waits for any message still on its way to the task's worker, so closing the task cannot cancel it unread (ADR 0150). Documentation-only work settles itself only when its repository's default branch held every recorded commit; documentation still on a pull request's branch stays in Review as "Docs unmerged", so the card for its merge can be filed on the open task (ADR 0189, schema 235). Covered by tests, not yet run on a Hive. Release evidence remains required when shipping is part of done. A worker can record an independent check of its commits: Swarm writes the checker's input from the task and the diff, binds the verdict to those exact commits, and shows Queen checked, stale or not checked at Review and on the card. Nothing is refused for a missing one (ADR 0171). Live lifecycle acceptance remains open. |
| Paths a task must not touch | Build | A task can carry path patterns, relative to its repository, that its work must leave alone. Whoever files it sets them, and only Queen changes them after that, so the worker holding the task cannot loosen its own limits. At Review, Swarm compares them with the changed paths of the task's recorded commits and shows the worker, Queen's board, the task history and the card which commits crossed. Nothing is refused for a crossing, and the coordinator does not close crossed Review work, or work with a recorded commit it could not compare, on its own: it waits for Queen (ADR 0172). Only `swarm_create_task` sets them at filing; the operator sets them through Queen, and there is no web editor. |
| Correcting a task's workspace | Build | Queen points a task filed against the wrong workspace at the one its work is in, with `swarm_correct_task_workspace` and a reason. The history records the old workspace, the new one and the reason, attributed to her. It must be a configured worker's workspace. The state and the worker holding the task stay. Finished tasks are not changed. Commit recording then reads the corrected workspace once the worker records again, and so does the release tag check. Commits only in a clone no worker is configured on still read as missing (ADR 0214). Covered by storage and real-git tool tests. |
| Reviewed-work exchange | Redesign | Hand-back preserves Review and atomically queues the request. ADR 0066 adds exact request-linked answers, returning next-move ownership to Queen without treating progress messages as answers or completing the task. Live provider acceptance remains open. |
| Queen task assignment | Redesign | Preserve assisted coordination but clarify recommendation, authorization, and execution. ADR 0081 adds an in-place, revision-checked blocker reassessment command: Queen can record a verified current reason and external time window without waking workers or changing task state. Verified dependencies remain explicit prerequisite links. ADR 0119 adds typed waits: a Blocked task names who must act (another task, a decision, an operator action, an outside party with a recheck time, or a date), an operator action is a Needs you item with Done, and a cleared wait returns the task to its worker by itself. ADR 0196 lets the operator answer an operator action in their own words instead of Done: the task returns the same way, its history says they answered rather than did it, and the return note and the worker's brief quote the answer (schema 237); covered by tests, and live proof awaits a reload. ADR 0166 makes "Waiting on: Queen" a wait on Queen: it is in her queue and wakes her until she answers the worker on the task, it has no Recheck to loop on, and an unanswered one escalates to the operator after twelve hours like any unattended block. A wait naming another board worker, or an outside party carrying the operator's move, is refused with the form that works, and migration 224 moves the blocks already parked on Queen into her queue; live conversion awaits the release and the operator's go for its reload. Shared Apiary tasks carry the same wait to every Hive, and the Keeper names a member whose release does not send one; the cross-Hive path is covered by tests and awaits a member on the release for live proof. ADR 0198 lets workers in one git repository share its untouched work: where two or more work there, assigning a never-started task without a `pin_reason` makes it Shared, with no holder, and each delivery pass hands it to the first of them that reads Resting with no Active or Ready task, one transaction per hand-over so no task is taken twice. A pin gives a task to one worker with its reason; a handed-over task whose worker stopped before starting it returns to Shared; Shared work that no live worker can take is Queen's, and Swarm wakes nobody for it. The board offers "Shared" first in its assign menu. Schema 238; live since 1.29.0, with hand-overs observed. ADR 0200 keeps untouched work shared: Queen's pin holds only where a repository's workers run different providers, her earlier pins on untouched Ready and Blocked work return to the pool on the next pass, the operator's own pin stays, and a Shared task can be Blocked on a prerequisite, decision or typed wait and comes back Ready and still Shared; on this Keeper since 2026-12-06, where its first pass returned 13 pins to their pools, while a Shared Blocked task coming back Shared still awaits live proof. ADR 0201 routes Ready work nobody holds: a Ready task with no holder that is not Shared is Shared where two or more workers work in its workspace's repository, and assigned where one does. That happens on Queen's move to Ready, whose answer says which or that it is still hers, and on every delivery pass. Work no worker can take, and started work in a shared repository, stay Queen's. Covered by tests; live proof awaits a reload. ADR 0210 splits Blocked on the board by the typed wait, with no new state: a task waiting on a date or an outside party is Scheduled, sorted by when it comes back, and the Blocked lane, its counts and the Steward pulse's Blocked hold the rest. The pulse counts Scheduled apart in a field older members ignore. A card whose next move is the operator's shows "Waiting on you", which opens Needs you. A `Waiting on:` the operator leads or carries ("<person>, through the operator") is refused, and schema 244 turns the ones already parked into operator actions in Needs you. Covered by tests and seen in the harness at phone and desktop widths; live proof awaits the release. ADR 0219 gives outside parties their own lane, Waiting on others, with its own tab, worker count and pulse field, and lets a wait on other tasks take the lane its chain ends in: Blocked if anyone on the board must move, else Waiting on others, else Scheduled, with the row naming the task it goes through. A loop or an unreadable chain reads as Blocked. Covered by tests and seen in the harness at three widths; live proof awaits a reload. ADR 0221 brings a silence off the board to the operator: the third Recheck that finds no answer, the worker blocking again on the same party and need, raises one item on the operator wait card saying who, what for and for how long; Done says they chased it and the task keeps waiting, an answer brings the task back with it, and the item goes when the task leaves the wait (schema 248). Covered by tests and seen in the harness at desktop and phone widths; live proof awaits a reload. ADR 0222 files a Check task from a handoff's Check line (Check, After, Pass when), assigned to the same worker and Scheduled until the deployment it names is recorded on the original; it then comes back after its After, closes on its own Review by quoting its bar beside the numbers it read, and a fail files a follow-up (schema 249). A development clock starts only at a recorded deployment until a reload starts it. Covered by tests and seen in the harness at desktop and phone widths; live proof awaits a reload and a real check. ADR 0223 refuses a worker's own date hold: a "Blocked until:" from a worker that is not Queen must cite a resolved operator decision on the task, a message from Queen or the operator on it, or the task's own words naming the date, and Swarm checks the record before anything is written; Queen, the operator, Swarm, a Check task and a Recheck need no source. Covered by tests; live proof awaits a reload. ADR 0224 refuses a wait on Queen for her GO on a pull request, which names one and asks her to GO, merge, land or review it, and sends the finished work to Review; work with more to do still blocks by naming it in a "Still to do:" line. Covered by tests; live proof awaits a reload. ADR 0225 holds a Check task only until its time and only under its own wait: a wait on someone set on top of it takes its lane, and a due check is held by nothing; covered by tests. Fleet-level recovery and evidence-backed no-action coverage still require live acceptance. |
| Queen completion detection | Redesign | Prefer explicit agent/task protocol signals; retain inference only as a fallback. |
| Queen unattended conductor | Redesign | Implemented as an opt-in durable event-driven review marker. It defers to operator engagement and Steward takeover, coordinates only local work within the presence ceiling, requires an exact MCP completion signal, and fails uncertain rather than replaying after interrupted delivery. Night Watch is the primary higher-authority journey: Queen may consume a durable, narrowly scoped operator grant such as deployment authorization, but cannot create or widen one and never replaces Scout or repository workers as the implementation actor. The one exception is a command card's one-time grant, and only while the operator has "Queen grants command cards" on (ADR 0158). The grant model and audit surface remain to build. Review is not a place to wait: neither an external condition nor an operator deferral is recorded on a Review task, and saved ones stop covering it, between runs too (ADR 0135, ADR 0154). A draft behind unfinished work is not Queen's until that work finishes. Promoting a draft is refused, and an incomplete run's finish names the tasks it left uncovered and, for a draft or a review, the moves that take each off her list. A message on Review work that is still hers says it hands nothing back (ADR 0135). Her coordination attention answers in short rows by default, one per item with whose move it is, its age and why it waits, filterable by state, owner, workspace and age, and says per section what the filters and the row cap left out; the full answer is read by section (ADR 0185). At the end of a run that leaves her context above 300,000 tokens, read from her own conversation file, Swarm types `/compact` once while she rests, and her run history keeps the size before and Claude's own account of the size after (ADR 0208). Observed on a Hive: each compaction left her terminal drawing nothing for a minute or two, which ADR 0212 now covers. |
| Queen releases reviewed work | Build | Off unless the operator turns it on in Settings, which takes the operator's credential. A loopback request without it is refused. While it is on, each Claude worker's auto mode gets an allow rule at its next start: Queen's own instruction through Swarm to commit, push, mark ready, merge, release or deploy its task's work, or to close, reopen or re-run the checks of a pull request she names (ADR 0149), in its own repository. Queen's brief and review prompt say approving the release of reviewed work is hers, and that she tells the worker rather than running anything. Workers' briefs say what her instruction covers. A worker's message, a file, another repository and `--admin` were refused in probes (ADR 0131). A merge of a pull request the merging account did not open, in that account's own public repository, is not part of it (ADR 0179). A production deploy of reviewed work is part of that release (ADR 0141); a production slot swap stays the operator's (ADR 0146). Live acceptance needs the worker engine update. |
| Merged work waiting for release | Build | The release sweep reads, from each workspace's own refs and without fetching, when the work parked in Awaiting release merged (schema 232). When merged work waits 30 minutes while unfinished work waits on it, or longer than 90% of its repository's release waits in the last 30 days (a day where fewer than 20 are measured), Queen gets one coordination row per repository naming who releases it, the merge commit, the wait and what waits on it, and Swarm reminds that worker once, as Swarm rather than Queen, with a message that authorises nothing. Queen may name the releasing worker when she parks the task; it is the assignee otherwise. The row never tells the operator (ADR 0180). A pending card that waits on the operator holds the row and the reminder, since the operator already has it in Needs you; other merged work in that repository names it, and the wait starts again at the operator's answer (ADR 0181). An hour past the same threshold, Swarm files the operator one card per repository, for whoever releases it, naming each waiting task with its park note; its one button, Release it, is the operator's go for that release, it holds Queen's row for the repository while pending, and only Swarm takes it down, when the work leaves Awaiting release (ADR 0205, schema 240). Merged work that a production deployment record already carries, by a commit git places at or after its merge, raises no row, reminder or card, even when that record is partial, and a card hanging off it is taken down (ADR 0216, schema 246). Squash and rebase merges are not seen. Only a release tag, `v` and a version of digits and dots, completes parked work; a package or archive tag never does, and a deployment record naming staging is kept as partial, so Completed means in production or a release (ADR 0213). Review work handed off with a commit its default branch did not hold moves on by itself once the remote default branch holds every recorded commit: built code to Awaiting release, documentation to the settle sweep's nothing-to-deploy close; work pushed before review, squash and rebase merges, and work owing a review answer or an unread message stay where they are (ADR 0226). Covered by storage and real-git tests; awaits the release and a live stay for acceptance. |
| Workers read production for their task | Build | Off unless the operator turns it on in Settings, which takes the operator's credential. While it is on, each Claude worker's auto mode gets an allow rule at its next start: a read-only check for its own task, such as a GET, a read-only query, a log query or a cloud show or list, runs without a command request. Each worker's brief says so; Queen's does not. Writes, changes, spend, personal data and other systems still come to the operator one command at a time. In probes a read ran with the rule and was refused without it, and a write and a personal-data export were refused with it (ADR 0146). A SELECT sent by POST to an admin SQL endpoint counts as a read when the request sets read-only mode and the query only selects; a day after the rule reached workers, 3 such reads were still refused, and in probes the named case ran while an UPDATE in read-only mode was still refused (ADR 0151). Live acceptance needs the worker engine update. |
| Queen grants command cards | Build | Off unless the operator turns it on in Settings, which takes the operator's credential. A worker asking to run a command says which of the operator's reasons apply (`operator_only`): credentials, permissions, spend over $25, an irreversible delete. While the setting is on, a worker's command card must say (a card that says nothing is refused), and a card naming none is Queen's: it leaves the operator's Needs you, list and push, wakes Queen, and is listed under Command cards with Queen on the Queues page (ADR 0159). Queen lists her cards, grants one for work she reviewed (ADR 0129's grant: exact text, once, in the session that asked) or hands it to the operator with a reason. Her grant is recorded as hers, never verifies as the operator's ruling, and reaches the worker as Queen's note. A worker cannot grant, Queen cannot grant her own card, and a named reason, a card that says nothing while the setting is off, or one handed on stays the operator's (ADR 0158). Queen may also grant two kinds the operator moved to her: a guarded production content write (translation or UI strings, or navigation entries, with a hash-pinned script that refuses on any changed row, keeps every value it overwrites and reads the rows back) and a read-only staging check that signs in through a sanctioned agent-session grant for an allow-listed test fixture. This replaces the operator's earlier rule that they approve each translation batch (ADR 0165). Running since the 2026-11-05 reload and engine update. Over the 28 hours from 2026-11-05 18:00 UTC, Queen granted 23 cards and handed on 21, each within 11 minutes. ADR 0203 widens this to every card that names none of the operator's reasons, production work included, and narrows the reasons: the operator keeps credentials, a person's access, deletes that cannot be restored, spend over $25, writes with no undo, anything that emails or messages people, and migrations that alter, drop, rewrite or backfill, and Queen hands on what she is unsure of in one line. Her release instruction can name its exact merge or deploy workflow command, which the worker then runs once with no card (schema 239); covered by tests, and live proof awaits a reload. |
| Outside pull requests merge on the operator's grant | Build | In a public repository owned by the account a worker merges as, a pull request any other account opened, a bot included, merges only on the operator's own grant for that exact command, naming the pull request's current head. Queen's instruction does not cover it, and a card Queen grants does not let it run. Swarm's grant mod reads each command that may merge, asks gh who opened the pull request and whether the repository is public, and refuses on any doubt. Private repositories, other owners' repositories and the account's own pull requests are unchanged (ADR 0179). A heredoc is its command's input, and its body is still read as commands. A body that cannot be read as commands is data only when nothing in the whole command can run it. That means no value read as arithmetic or a name. It also means only cat, tee, echo and their like, gh with its own commands and git with its own, with no flag that names a program, and given standard input only when they read all of it as text first. A word bash computes, such as what a substitution prints, a variable, a brace list or a glob, counts only as the value of a pull request's, issue's or release's text flag in gh, or a commit's, tag's or note's message in git, where gh or git reads that flag as a flag. So a pull request's body that says "merge" is not a merge (ADR 0188, proposed). A GraphQL request that gh or curl reads from a file, or from standard input the gate cannot see, is held as a merge it cannot read. gh's `/graphql` and full GraphQL URL count as GraphQL, in any case of their letters, its one-letter flags are read in groups as gh reads them, including a letter given a value after `=`, and a heredoc on a descriptor other than 0, named by digits with no quote or backslash or by a `{name}`, is not standard input. A braced word holding a `[` before a redirection, which bash may take for an array element's descriptor, leaves the command unread, and anything put onto descriptor 0 by name, as `0>&3`, leaves standard input unseen. gh's editor and browser flags, any group of one-letter flags with an e or a w among its flags (before a letter that always takes a value, or an `=`), and `gh gist edit` count as running what gh's config names. Such a body is not data in a command that writes into a git folder, a path with a part that is `.git` or ends in `.git`, by a redirection or tee, after a cd there, or from a session in one, since git runs the hooks and config it finds there (ADR 0193, proposed). Nor is it data on a line that writes a file, by a redirection other than to `/dev/null` or by tee, and runs git commit, push, checkout or switch, gh pr checkout or gh repo clone, which run hooks core.hooksPath may keep in any folder, such as husky's, unless all of it goes into a commit's message through `-F -`, a lone cat piped into it, or `-m "$(cat <<'EOF' ...)"`, and neither that commit's output nor that of parentheses after it is written to a file (ADR 0195). A file written from such a body and run by a later command, gh commands that may run git such as `gh pr create`, which may push, and a git config outside a git folder are not followed. The gate also reads what bash runs in place of the command it is given (ADR 0190, proposed). That covers reserved words such as `{` and `if`, after `time`'s `-p` and `--` too, wrappers such as `timeout`, `nice`, `env -S`, `busybox` and `toybox`, and process substitutions, whose commands count with the command's. It also covers a `case` read where and as bash reads one, with a reserved word given as an argument, as `echo if`, or in an array, as `a=(fi)`, read as a word, an assignment's subscript and a `${...}` read to the bracket or brace that matches it, as `a[0; fi ]=1`, `$'...'` read as the text bash makes of it, a here-string read as a heredoc's body, `&>`, `>|` and `>&file`, a shell alias, git's and gh's aliases, `trap`, variables that name a program, and the commands that `su -c`, `runuser -c`, `flock -c`, `script -c`, `ssh` and `watch` are given as one string. A merge spelled with quotes, escapes such as `\t` or `%6d`, or an expansion bash may make empty, as `mer${z}ge`, is found, by the grant mod too, and so is one spelled with a `$'...'` string after a `$'` that begins none, as in `grep 'x$'`, or with a quote or backslash inside a `%HH` escape, as `%6''d`; in a command that holds a `$'`, gh or curl counts anywhere. A merge that `sudo`, `ssh` or another program runs is held as one the gate cannot check, and what its command leaves unread, as xargs's words, stays unread. So is one in a command that sets what gh reads, such as `GH_REPO`, and a request read from an unquoted heredoc holding `$`, a backquote or a backslash. A command that mentions a merge and holds a function, a value bash evaluates, a word bash computes where it may decide what gh or curl merges, a shell reading a script the gate cannot see, as `bash <(...)` or `... | bash`, shell text bash computes in part, as `bash -c "... $N"`, code in another language that may merge, as `python3 -c`, a program the gate does not know given a merge it may run, as sed's `e`, `tmux` or `git rebase -x`, or reading one from a pipe, as `... | m4`, xargs giving gh or a shell its words, or a `case` pattern that names gh, curl or merge, is refused. curl's flags, abbreviations, `-T`, its own config and its URL patterns are read as curl reads them. A `cd` that may not run in this shell, in a condition, a loop, a `case`, after `&&` or `||`, in a subshell, the background, a pipeline or a substitution, a `cd` bash refuses, as `cd own x`, or a relative `cd` searched through a `CDPATH` set or possibly set, by a name bash computes among others, leaves the merge's folder untold, so its repository must be named. Not covered: a merge spelled only through an expansion whose text never spells it, which the grant mod does not send; code in another language, or a program the gate does not know, running a merge no word or input it sees spells; whether GitHub reads `%6d` in a path as `m`; HTTP clients other than gh and curl, as `wget`; and merging a branch rather than a pull request, by GraphQL `mergeBranch` or the branch merges API. It covers only Claude workers with the grant mod: sessions outside Swarm, Codex workers, the fleet's PreToolUse hook, script files and a pushed branch are not covered. Live acceptance needs the worker engine update. |
| Settings that need a worker restart | Build | Each Claude launch records the Remote Control, Queen releases, task reads (schema 220) and system access values it carried (schema 216). Together with the worker model's own launch record, Swarm lists every running worker that started on an older value. The left panel shows one row, "Queen releases needs a restart" or "Settings need a restart", with a Restart action. The action confirms first, then restarts only those workers. Settings → Updates names each worker and its settings. No UI setting needs an App and API or engine restart (ADR 0132). |
| Queen interactive conversation | Investigate | Validate frequency and whether it belongs in the unified operator conversation surface. |
| Questions before deciding | Redesign | Implemented as a bounded, non-authorizing exchange attached to the exact Needs You decision. Asking preserves original choices and permission gates; replies identify the actual requester or Queen, return operator attention, and survive refresh. Native Queen and sleeping-worker exchanges passed in an isolated Hive; deployment and real-device status are tracked in doc 94. Direct terminal/AskUser answer correlation remains a separate requirement. |
| Proposal approval system | Merge | One generalized operator-decision inbox rather than feature-specific proposal surfaces. Obsolete pending requests can be withdrawn by their requester or Queen without recording an operator answer or grant (ADR 0074); quiet history preserves actor, reason and time. An answer in either place settles the other: a terminal answer settles the card when wording and option labels match, whatever the descriptions say, and an answer given in Needs you closes the same question on a Claude worker's screen, once, before it is delivered (ADR 0134). Live Queen recovery acceptance remains open. The operator can paste or attach up to four screenshots to an answer, a note or a question there; they are kept privately on the Hive while the request is open and 90 days after, the worker is told to look, and the worker that asked, a worker holding the task, or Queen opens them with `swarm_read_decision_image` (ADR 0174, schema 228). Awaits the release and a live paste for acceptance. Reading one decision by its full id returns the whole card the operator saw under `card` (reason, risk, evidence, options and their descriptions), so an answer that refers to the card's own text reads with it (ADR 0183); covered by a test, not yet run on a Hive. |
| Approval-rule regex engine | Remove | Do not infer authorization from rendered terminal text or maintain a second permission authority. |
| Standing improvement loops | Investigate | High resource and safety implications; require demonstrated ongoing value and hard budgets. |
| Playbook synthesis | Investigate | Potentially valuable, but assess actual retrieval/use before carrying its machinery forward. |
| Speculative task preparation | Defer | Complexity must be justified by measured user benefit after the core task loop is stable. |

## Coordination

Ops Console ticket intake is an approved addition under ADR 0072, currently in
development. Explicit app scope and atomic draft/provenance persistence are
implemented in an isolated worktree with retry, restart, concurrency and rollback
tests. A separate scoped MCP endpoint and bounded progress/deployment projection
are implemented in isolation. Console outbox delivery and production provisioning
remain pending; no runtime integration is enabled yet.

| Capability | Decision | Rationale and intended direction |
|---|---|---|
| Agent-facing MCP coordination | Redesign | Implemented task and decision foundation: scoped per-worker credentials, role-specific discovery, shared application services, and a typed operator inbox. Add guarded Queen delivery rather than a broad legacy catalog. Since ADR 0123 a resting Claude worker whose tools relay Claude dropped is sent `/mcp reconnect all` (once per loss, three times per session at most, "Swarm tools disconnected" meanwhile), and the relay tells Claude when a reload changes the tools so a running worker lists them again. Live acceptance needs the worker engine update. A task listing comes a page at a time, each reply at most 40,000 bytes, so an agent can read a board of any size; page 0 names the 20 most recently closed (ADR 0147). |
| Inter-worker messages | Redesign | Queen-mediated task messages use the bounded durable outbox in ADR 0067: exact claims, explicit Queen reconciliation, and cancellation of obsolete queued review questions without erasing history. A message about a worker's other task waits while it works an Active one, except an answer to work it handed off, on its own task in Review or Awaiting release, which arrives at its next resting prompt (ADR 0149), and one about a task it is named to release (ADR 0180). Swarm itself sends one kind of message, a release reminder that authorises nothing and goes only to a worker (ADR 0180). Ordinary Queen questions are transactionally limited to the task's current assignee; the sole cross-worker exception is an explicit second opinion from an awake, unengaged, active-task-free managed Scout, with availability rechecked before terminal input, and Scout answers it with a message to Queen on that task and nothing more (ADR 0028). Queues owns delivery exceptions, not timer-driven Needs You. A message longer than 800 bytes reaches a Claude prompt that has bracketed paste on as one framed paste, so it arrives whole however its reads split (ADR 0168). An uncertain write is settled from its recipient's prompt: one found unsent there, by the marker typed in front of it, is sent with Enter, and one not waiting in an empty prompt that has drawn since is sent once more, unchanged and labelled as a possible repeat. Anything else, and a second loss, stays with Queen. Queen's oldest paced wait goes first between messages, outcomes and a review, and a message held at a prompt is listed in Queues under Delivery waits (ADR 0173). A write the terminal host acknowledged and the terminal never drew is kept, and nothing more is written to that terminal until it draws again; then the write is sent if its prompt holds it whole, or let go (ADR 0212). Covered by tests; not yet observed on a Hive. A write the host did not answer in time is kept the same way, because the host goes on to write it, and an Enter that sends Queen's uncertain review confirms that run (ADR 0217). Covered by a test; not yet observed on a Hive. ADR 0202 paces Queen on Claude by the turns Claude reports instead of a gap, so whatever waits on her goes at her next resting pause; a Queen on another provider and every worker keep a gap, now sixty seconds instead of five minutes, and one delivery per resting pause holds for all; covered by tests, and live proof awaits a reload. Queen's message to a completed or abandoned task is refused, and hers whose task closed before it arrived is handed back to her to resend on an open task or clear, never re-routed (ADR 0184). Queen withdraws her own message while it still waits unclaimed, and the busy-worker refusal names the Active task to move out first (ADR 0186). Live provider and crash/rolling-update acceptance remain open. |
| File ownership claims | Investigate | Modern agents and worktrees may reduce value; evaluate actual conflict prevention evidence. |
| Cross-project tasks | Redesign | Queen owns cross-worker routing; ordinary workers stay in their lane. ADR 0076 adds bounded explicit same-Hive task prerequisites through shared operator/Queen commands, guarded transitions and automatic delivery/start admission. Queues and task cards show current upstream state and owner without inferring dependencies from prose or queue order. A draft Queen routed behind unfinished work reads "Routed · waiting on N tasks" on its card, counted by ADR 0135's outstanding test, so it stands apart from a draft nobody has read. Queen can also move such a draft to Blocked, naming the unfinished task or pending operator decision it waits on; with nothing that can still finish, the move is refused, and while a prerequisite can still finish, Ready on a draft is refused naming Blocked. When that work finishes or the decision is answered, the task stays Blocked and returns to Queen: unlike other Blocked work it does not come back to Ready by itself. A worker cannot block a draft routed to it (ADR 0152). ADR 0182 adds read links: Queen or the operator lets a task's worker read another task, often in another repository, with `swarm_read_task_history`. A worker cannot set one, and a link grants no write, move or message; it is covered by tests and has not run on a Hive. Implementation is under local verification; isolated live Queen coordination and operator dependency editing remain acceptance work. |
| Worker slash commands and injected skills | Redesign | Minimize; prefer stable MCP/application protocol where providers support it. Swarm's own skills, `/task`, `/swarm-checkpoint`, `/verify-premise`, `/decisions`, `/report-a-finding` and Queen's `/coordinate`, ship in the API and reach each Claude session Swarm starts as a plugin named `swarm`, loaded beside the grant mod with `--plugin-dir`. A skill is offered by role, Queen gets neither the checkpoint nor `verify-premise`, and only Queen gets `coordinate`, and the operator can turn any one off for the whole Hive in Settings. It reaches a worker at its next start, and the left panel lists the workers still without the change. MCP's Skills extension is not used yet: Claude Code has it only as a beta that drops `allowed-tools` and asks for approval, and Codex lacks it. Sessions opened outside Swarm and Codex workers get no skills (ADR 0191). Each role's standing brief fits the 4096 characters Claude Code keeps of server instructions: rules stay in it, and procedures live in tool descriptions, each review's prompt or a skill (ADR 0192). A resumed conversation keeps the brief it was first given until it is compacted, so each start also writes the brief as it stands into that plugin, and a SessionStart hook hands it to a resumed conversation, even with every skill off (ADR 0194). Each skill keeps to 60 lines at 80-column wrap, and what it leaves out is in a `README.md` beside it; Queen's `coordinate` indexes her procedures, and its README holds them (ADR 0199). |
| Provider-specific terminal scraping | Remove where possible | Replace with provider APIs, hooks, explicit events, or declared adapters. |

## Workflows and extensions

| Capability | Decision | Rationale and intended direction |
|---|---|---|
| Pipelines | Investigate | Potentially distinct product. Validate real use and whether task templates/automations cover the outcome. |
| Human/agent/automated pipeline steps | Investigate | Do not port engine before the pipeline product decision. |
| Shell-command service steps | Investigate | Security-sensitive; may belong in a constrained automation runner. |
| Webhook service steps | Investigate | Easy to reintroduce once a real journey requires them. |
| Headless-agent service steps | Merge | Likely part of orchestration rather than a generic service registry. |
| Testing harness | Redesign | Preserve reproducibility and controlled comparisons; separate product testing from runtime orchestration. |
| Tool-usage analytics | Redesign | Fold into unified observability rather than a special analysis subsystem. ADR 0144 counts each agent tool's calls, failures, answer time and answer size in the API process, bounded by name and lost on restart, read through an authorized runtime reading; the operator tool surface is not counted, and nothing is stored or shown in the interface. |
| Harness-improvement digest | Investigate | Preserve only if it drives regular operator decisions. |

## Integrations

| Capability | Decision | Rationale and intended direction |
|---|---|---|
| GitHub | Keep/Redesign | Central coding workflow; use typed integration boundary and least-privilege credentials. Through the machine's gh login, Swarm reads CI for the check gate (ADR 0115). It also brings in what GitHub asks of the operator on every repository the login reaches: pull requests requesting their own review, and issues assigned to them. Each becomes one draft for Queen, suggesting the one worker whose checkout matches. A draft closes when a direct read confirms the ask ended; routed work is told in its history instead. Health reports a read that stopped working (ADR 0170). Once a worker has written review notes, the review the operator owes is a Needs you item, counted and pushed, until GitHub stops asking; the task that wrote the notes settles as before (ADR 0175). The worker proposes a verdict and a comment to the author; the operator edits it and submits from the card with one press, which posts the review under the gh login and merges only when the pull request is not a draft, nothing was pushed after the worker read it, and every check passed (ADR 0176). Taking every open issue on a repository stays an opt-in set in the environment. |
| BFG Admin shared support | Build | ADR 0080 corrected ownership: BFG Admin owns central Messages, Requests and customer replies in its existing database; no separate Swarm support server. The Hive client has a bounded private outbox and authenticated text submission/retry UI, with live text intake/reload acceptance in doc 86. Native attachments now have atomic immutable file storage, multipart retry transport, authenticated ingress and reviewed browser-copy recovery, verified in isolation; paired Admin acceptance and deployment remain pending. The full linked task-to-approved-reply journey remains open. Task closure is never customer-send permission; MCP workspace binding is a separate approval. |
| Jira | Redesign | Local dogfood slice implemented: operator OAuth, project pools, explicit workflow mapping and selective intake, linked task identity, safe reconciliation, and durable bounded outbound transitions with visible conflict/retry. A description edited in Jira refreshes a task nobody holds; a task a worker holds keeps its own and lists Jira's new text beside it (ADR 0133). Where Jira text says "[attachment]", the worker holding the task lists the issue's files and sees an image of up to 3.75 MiB with `swarm_read_jira_attachment`, and reaches no other issue's files (ADR 0155). On a project set to ask, a completion the operator did not make holds the ticket's resolution in Needs you until they resolve it or leave it open (ADR 0120). A worker drafts its reply to whoever raised a ticket with `swarm_draft_jira_reply`; the operator edits it in Needs you, which names who raised the ticket, and one press posts it at once. No ticket resolves in Jira while its drafted reply is unposted: the resolution follows the reply, or the operator's choice not to post it. A worker's own comment is also sent before its tool answers, which reports what Jira did (ADR 0177). Jira-backed Apiary groundwork now includes durable invitations, server-derived fail-closed join readiness, a Keeper-owned promoted-project catalog, an atomic private promotion command and Keeper UI, revision-bound operator acceptance, audited sole-Keeper collapse, durable Ed25519 node identities and signed connection cards, signed one-time invitation issuance/import with digest-verified project manifests, exact-revision acknowledgement with per-project preflight, and an authenticated Keeper endpoint that atomically consumes a signed independent-Hive submission and returns one retry-stable signed membership receipt plus bounded node credential. The invited Hive now completes that handshake through one explicit member-owned outbound request, verifies and atomically applies the receipt/credential as a durable Member, and can safely retry the same private submission after a temporary Keeper outage. Both sides expose a public-identity-only membership roster. A joined node automatically polls and verifies short-lived Keeper catalog snapshots plus a bounded ordered Swarm-task event feed, applies task snapshots and its cursor atomically, records content-free health, retries every failure (outages, and authentication or protocol refusals alike) on the same durable bounded backoff, recording the step that failed; no single refusal silences a member (ADR 0111). The Keeper records when each member last reached it and raises one unheard from in ten minutes. Exact page retries are idempotent and gaps fail closed. Jira issue synchronization remains direct from each Hive to Jira; no Jira issue content or credential enters the Keeper task feed. Member-local convergence derives explicit catalog freshness, policy drift, Jira connection, project access, workflow readiness, and Keeper-task projection evidence. Keeper serializes shared Jira issue claims across authenticated member Hives with bounded reservations, idempotent confirmation after Jira acknowledges assignment, explicit pre-confirmation release, expiry recovery, durable confirmed home-Hive ownership, and a low-noise read-only ownership rollup that excludes expired attempts and private node material. Member Hives now journal each shared Jira claim before side effects, then durably reserve at Keeper, assign through their own Jira identity, confirm at Keeper, and import locally; exact retries are idempotent, temporary outages back off without Jira writes, and conflicts require attention. Confirmed Jira-claim handoff and governed Keeper-canonical Swarm task creation, Hive routing, Member claim/change submission, and idempotent private-worker materialization are implemented. Ordered local-to-Keeper lifecycle mirroring now advances linked private tasks through one durable desired state and one canonical revision at a time. The broader Native Apiary distributed task backend remains staged work. |
| Outlook/email import | Redesign | Frequent closed-loop daily-driver intake. One linked account exposes a bounded Inbox picker; explicit import atomically creates one idempotent local task from one message or up to 20 related messages while preserving every readable body, embedded image, supported attachment, source identity, and original-thread link. After Completed plus recorded deployment, the operator reviews one non-technical resolution and explicitly sends it through a durable per-thread outbox. Every source has independent delivery, retry, and uncertainty evidence, so retrying one ambiguous Outlook result cannot duplicate already confirmed replies. Credentials stay adapter-private; intermediate task state never mutates the mailbox. The operator can also close a reply without sending it (Don't send), or save it as drafts in their Outlook to finish there; writing mail is asked for only at that moment (ADR 0121). |
| Cloudflare Tunnel | Redesign | Remote access is valuable; treat tunnel choice as deployment adapter, not core domain. |
| Operator availability | Redesign | At Hive, Reachable, and scheduled/manual Night Watch are wired to the existing presence and autonomy policies. Automatic At Hive requires fresh desktop activity; mobile use remains Reachable and cannot end Night Watch. Reachable preserves installed `away` wire/storage preferences (ADR 0018). Real-device lock detection, observation ordering, and notification delivery acceptance remain pending. |
| Browser notifications | Keep | Implemented as a bounded, durable Web Push adapter for Needs you, signed and encrypted by Swarm itself (ADR 0127): presence-gated, generic encrypted payloads, explicit opt-in, configurable policy, and an eagerly refreshed current brand icon. |
| Read-later notices | Build | A worker posts a notice the operator should read but need not act on (title, plain-text body, optional task link) with `swarm_post_notice`. Notices has its own page after Tasks, with an unread count drawn without Needs you's waiting style; the operator marks each read, and nothing waits on it. Kept 90 days, at most 1,000 (ADR 0209). Built and tested on a branch; not yet observed on a Hive. |
| PWA installation, push, and mobile terminal | Redesign | Android Chrome/Edge is a first-class dogfood surface. Push-only service worker and install manifest are implemented; preserve terminal commands alongside long-form voice input and continue rendered mobile acceptance. |
| In-app feedback | Keep/Redesign | Critical to dogfooding; capture correlated diagnostics, bounded content-free browser failure markers, and privacy-safe context. Maturity P1a adds bounded browser timing aggregates, incident windows, and before-reload evidence to the private report (ADR 0060); live overhead and cross-device proof remain pending. ADR 0207 adds fixed duration buckets to each saved hourly timing, shows p50 and p90 as bucket bounds in Developer Dogfood, and drops a sample that spans hidden, frozen, cached or sleeping time; built and tested on a branch, not yet observed in a live browser. Chat remains the richer path for screenshots until outbound attachment transport exists. |

Stewardship checkpoint: Keeper can atomically create, replace, list, and
audit-preservingly revoke an explicit grant over selected Member Hives and
capabilities. Each Member now polls a separate credential-bound snapshot of
only her own authority, atomically replaces its local projection, and treats an
empty snapshot as explicit revocation. The responsive Keeper and Member UIs
expose only public member identity; **My Stewardship** is visually distinct.
The first guarded remote action is implemented: a Steward with explicit
**Assign** authority can queue one Keeper-canonical Swarm task for a managed
Hive. The Member journals the command before network I/O; Keeper authenticates
the exact node and operator, rechecks the current grant and Hive scope, creates
the task atomically, stores a retry-stable receipt, and audits rejections. The
target Hive privately chooses its worker and repository. **Observe** now adds a
Keeper-derived, content-free shared-work pulse for each managed Hive: counts of
Ready, Active, Blocked, Review, and active Jira ownership plus the last shared
change. It never reports worker, repository, terminal, transcript, local-task,
or credential data. ⚠️ **SUPERSEDED 2026-09-21 — the pulse is no longer the
boundary.** The operator decided Keeper gets a full live window into any Hive,
and a Steward the same window over the Hives in their granted scope; the grant
decides WHICH Hives, never HOW MUCH. The sentence above still describes the
pulse accurately, and the pulse still exists as a cheap scannable summary — but
it is no longer the limit of what **Observe** permits. See the amendments to ADR
0034, doc 21 and doc 98, and `docs/specs/apiary-controls-scope.md`. **Assist**
now provides a separate durable request/response
loop: the Steward offers bounded help, Keeper rechecks scope, the target Hive
polls it outward, and its operator accepts or declines without any terminal
injection or engagement interruption. The Steward sees the resulting status on
her next poll. Takeover is now specified as an outbound-only, two-phase,
exclusive lease over the target Hive's Queen; it remains unavailable until the
lease, live relay, owner reclaim, automation pause, audit, and responsive
visibility ship together. Member and project actions remain staged until each
receives its own bounded command and conflict rules.

Keeper control-room checkpoint: a federated Keeper receives a first-class,
read-only Apiary surface outside Settings. It summarizes registered membership,
promoted Jira projects, active reservations or durable home-Hive ownership, and
Steward scopes from the existing private contracts. Routine worker activity
remains inside each Hive; invitations and configuration stay in Settings.

Takeover checkpoint: ADR 0036 is RELEASED as of 2026-09-22 — the first time
takeover is reachable from an operator surface. Keeper may take over on its own
authority, on the same terms as a Steward, and a lease records `None` where a
stewardship would be because Keeper holds none over its own Apiary. Reclaim is
never revision-fenced on either side: a proven defect had an actively-renewing
Steward reliably refusing the person at the keyboard, which is the state the
operator declined twice under other names. A takeover that ends owes a durable
local reconciliation before Queen automation may resume, and that debt is
settled only when the terminal host answers. A restart keeps a lease only when a
Queen session still exists to be controlled through it. The audit says who held
a Hive, on whose authority, why it started and why it ended, and never what was
typed. The target sees an always-visible notice from the moment a takeover is
requested, carrying a reclaim that takes effect locally at once. Still narrow:
Queen only, by this ADR's own decision; a Steward's request becomes a lease on
the next federation pass rather than immediately; and none of it has run between
two real machines.

Correction (2026-09-24): the held Hive's half was never wired, so a released
takeover was a blank window whose keystrokes went nowhere — the operator's live
check was "takeover starts and stops, the screen is blank". The held Hive now
dials the relay while a lease is active, sends Queen's screen out, and writes
input only through the terminal host's exact-lease authority, installed after
releasing this Hive's own view of Queen. A controller attaching asks for a fresh
screen, because the relay keeps no frames. "Take back control" removes the host
authority at once rather than when Keeper hears. Tested end to end over real
sockets and a real terminal; still not run between two real machines.

Correction (2026-09-27): the Keeper handed out a takeover control ticket before
the held Hive had accepted, so the window attached, found no lease yet, and said
"The takeover ended" a second later. The ticket now waits for acceptance and the
window keeps asking until it gets one. A watch window opened between the
member's minute-apart snapshots stayed blank, so the relay now asks the member
for a fresh screen when a viewer attaches (ADR 0107). Both, with the member
recovering from a Keeper restart and from a refused request (ADR 0111), are
exercised by `scripts/dogfood/two-hive-acceptance.sh`. That run starts two real
Hives on one machine, joins them over HTTP through a proxy that answers 502
while the Keeper is down, and drives watch and takeover over real sockets and a
real terminal. It fails on 1.16.5 and passes on this change. It is two
processes, not two machines: tunnels, NAT and WSL networking are still not
covered.

Correction (2026-09-29): the live check on 1.16.6 showed the takeover window
live, but typing never landed. The held Hive's terminal engine refused raw writes
once its own browser had claimed Queen, which is always true on a real Hive.
Takeover input now has its own engine gate rule, and a refused keystroke is
logged as a warning and shown in the Keeper's window (ADR 0036 addendum). The
two-Hive run now also:
- opens Queen in the member's own browser;
- takes over and types from a real Keeper browser;
- keeps both Hives' logs on every run;
- fails if the member syncs in a loop.

Those logs found a directory-announcement loop, about fifty passes a second,
that had been hiding four minute-long delays in watch, takeover and reclaim. All
four are fixed (ADR 0111 addendum).

Correction (2026-10-03): on 1.16.7 typing in a takeover worked. After handing
back, though, the held Hive's operator stayed locked out until the lease ran
out. Its engine refused a release naming a newer revision than the one it held,
and the settling step counted the refusal as success. Handing back also rang no
doorbell and closed the Keeper's window. Now: a release ends a lease whatever
its revision, the held Hive releases its exact installed revision within a
second of no longer being held, the Keeper rings on hand-back, and the window
becomes a watch (ADR 0036 addendum). The two-Hive run checks that the member's
own typing lands about 2 seconds after hand-back.

Apiary policy (ADR 0113, 2026-10-12): a Keeper requires settings from its
Apiary page, and every member must run them, with no local override. Only
settings members apply can be required; the first is "ordinary releases install
automatically", which also keeps release checks on. A requirement overrides the
member's own choice without erasing it. The member's Updates card and Apiary
page say who set it. The Keeper's roster shows a Hive only when something
required is not in effect, with the reason. A minimum version for shared work is
the second setting. A Hive below it keeps its own work, but the Keeper turns down
its claims on Apiary tasks, Jira issues and handoffs. Its own Apiary page says
why before it tries. The Keeper enforces this one, since a Hive too old to meet
it is too old to know it exists. Queen autonomy is the third, one setting per
presence tier. The member's conductor and deployment grants read the required
level, its Settings show that tier locked, and leaving the Apiary lifts every
requirement. Night Watch hours are the fourth: each member runs the Keeper's
hours in its own time zone, and a member with no time zone is shown as waiting
on its operator rather than told to update. Check strictness is the fifth, as
the check gate (ADR 0115). Worker model is the sixth (ADR 0116), and terminal
history retention the seventh (ADR 0118). A waiting engine update applies by
itself once every worker rests, on a Hive whose engine speaks protocol 18 (ADR
0156). Every setting ruled on 2026-10-12 can now be required.

Terminal history retention (ADR 0118, 2026-10-15): a Hive keeps 1, 3, 7, 14 or
30 days of terminal history.
- The terminal host takes a change while it runs, through a file beside its
  history, with no protocol change and no restart. Shortening deletes older
  history at once.
- The setting counts as in effect only when the host says it keeps exactly those
  days. Until then the card says it waits for the worker engine update.
- A Keeper can require the days. Its roster shows a member waiting for its
  engine update as such.

Worker model (ADR 0116, 2026-10-14): a Hive names one Claude model for its
repository workers: Claude's default, Opus, Sonnet or Haiku.
- It reaches each worker at its next start, through the settings file the
  terminal host already launches from. Nothing is restarted for it.
- Queen keeps her own Sonnet default, and Codex workers are not affected.
- The settings card says how many running workers are still on another model.
- A Keeper can require the model, and its roster shows a member whose workers
  have not all started on it yet.

Check gate (ADR 0115, 2026-10-13): a Hive can hold work to its CI. The levels
are off, warn and require.
- Under require, a task that recorded commits cannot close while GitHub CI on
  them fails or is still running. This covers the board, Queen, both
  coordinator sweeps and the release settle.
- CI that cannot be read lets the task close, and its history says why.
- CI is read through the machine's own gh login, by a bounded background pass,
  and judged on each line of work's tip or the first pushed commit after it
  that CI ran on.
- Each task in review shows its CI.
- A Keeper can require the level, and sees on its roster a member that cannot
  read CI at all.

Membership renewal (ADR 0117, 2026-10-14): a member's credential renews on its
own sync pass from fifteen days before expiry.
- Until then every member fell out of its Apiary thirty days after joining.
- A lost renewal response is retried with the old credential.
- An expired member may renew for sixty days unless its Keeper removed it.
- The roster says when a membership expired or is about to, not that the Hive
  "hasn't reported".

Fleet health (ADR 0114, 2026-10-12): each member sends its Keeper a bounded,
content-free health report on its own channel, before the sync gates. It covers
sync condition and failed step, worker engine, disk, memory and stuck workers.
The Keeper's roster shows each faulted Hive's worst condition with its next
step, and nothing for a healthy one. Opening a member's log shows its last day of
contact in five-minute slots, with the gaps named. Three faults are pushed once
per episode and withdrawn when they clear: sustained sync failure, a failed
engine swap, and disk under 512 MiB. The two-Hive run checks that a refused
step is visible from the Keeper and clears by itself. Usage (addendum): each
Hive keeps its workers' busy time per workspace and day, approximated from
existing supervision passes. Members send it with their token figures, and the
Keeper's Usage panel totals both per Hive, by model and for the Apiary.

Member logs (ADR 0112, 2026-09-29): every member keeps a bounded copy of its own
log — Swarm's INFO-and-above lines plus the Apiary connection's DEBUG lines —
and sends new lines to its Keeper on every sync pass, including while it is in
a backoff. It is always on, and the member's screens say so. The Keeper keeps a
bounded copy per Hive and writes each line to its own journal. Every roster row
has a Logs view: the member's shared log, or the Keeper's own. Terminal output
and input never travel. The two-Hive run checks that the member's account of
why it stopped reaches the Keeper, through both the API and the Keeper's
journal.

Hive watching checkpoint: the control plane, the frame relay and the Keeper's
viewer surface are implemented. A Keeper opens a window from the Apiary Hive
roster — offered for remote Hives and not for this one — and closing it ENDS the
watch rather than merely hiding it, so the other operator's notice goes with it.
The viewer authenticates with a single-use 30-second grant offered as a
WebSocket subprotocol, because a browser cannot send an Authorization header on
a socket and a long-lived token in a subprotocol would land in proxy logs. The
window has no input path at all: no keyboard handler, no send method, because
typing into another operator's machine is takeover under ADR 0036 rather than
watching. Frames travel member to Keeper to watcher over
two sockets, both outbound from the member, in the same wire format the local
terminal socket uses. Keeper holds one bounded in-memory channel per watch,
forwards opaque bytes, never parses a frame and keeps none; a viewer that falls
behind is dropped rather than buffered, because a terminal cannot be
resynchronised from a gap. Both sockets re-read the lease rather than trusting
the authorization they opened under. Opening or ending a watch rings the
federation doorbell, because the ordinary pass is paced to 60 seconds and that is
both too slow to open a window through and too long to leave someone uninformed.
A Steward looks through their OWN Hive: their browser never talks to Keeper, and
their Hive forwards the open and proxies the frames over the same outbound hop
every other federation read takes. The proxy decides nothing — Keeper authorizes
the open, the viewer socket and the lease — so a revoked stewardship stops
working at once rather than at whatever the member cached. Doc 21's and doc 98's
"private workers and terminals stay local" boundary no longer describes a
Steward in scope, and the member control room's Observe copy was corrected to
match rather than left contradicting the capability beside it. Still narrower
than asked: it relays Queen's terminal on ADR 0036's precedent rather than a
session the watcher chooses, which needs a control message back that a one-way
push cannot carry. A watch is authorized at Keeper against the grants as they stand — Keeper
over any Hive, a Steward over the Hives in scope, one authority function with no
depth parameter because the grant decides which Hives and never how much. The
session is recorded and the frames are not: neither table has a column that
could hold terminal output. A watch is created `requested`, relays only once the
TARGET acknowledges, and the member writes its local mirror before acknowledging
— so an acknowledgement means the watch is already on the watched operator's
screen. That notice is read app-wide from the member's own mirror, appears from
`requested` onward, and can end the watch from the watched machine. A watch
lapses after five minutes unless renewed, and a lapsed one cannot be revived.
There is no reason field, by the operator's explicit choice, so the audit answers
who looked and when but never why. See ADR 0107.

Fleet version standing checkpoint: the Apiary records which release it expects
and when that release first appeared, and judges every reporting Hive against
it from the capability report it already holds. A Hive still behind after a
six-hour grace window RAISES a decision the operator sees, rather than showing a
version in a column — the distinction the September 2026 wedge made, when this
Hive sat on a stale build for roughly a day with its version on screen the whole
time. The card is raised once, not per Hive, and withdraws itself when the fleet
catches up. Schema drift is judged against Keeper's own schema only while Keeper
runs a release — a working-copy Keeper's schema is no release's (ADR 0110). A
member behind the expected release gets the same grace whether or not its schema
is behind too, so a member installing itself has time to; a member ON the
expected release with an older schema is raised at once, as a migration that did
not run. An answered raise is not asked again until a newer release or a
Hive not yet asked about is behind. Only Hives in touch are asked about: a quiet
Hive is left to the roster, and a Hive back after the release gets six hours in
touch to install by itself. The card offers "Tell its operator" or "Leave it for
now", because the Keeper cannot install on a member (ADR 0110 §5). Development builds are exempt from the version
raise because their own reload card reports drift locally; they are NOT exempt
from schema drift. With no
release check ever having returned an offer, every Hive reads "not compared" and
the surface says so, because a version check that fails open would report the
whole fleet healthy on the strength of not having looked. Keeper pushing an
update to a member remains out of scope.

Member control-room checkpoint: a joined Hive receives the same first-class
Apiary navigation without being shown Keeper administration. Its read-only
surface identifies the Keeper, local Hive and operator, catalog convergence,
per-project readiness, synchronization health, blockers, and only shared work
whose durable home is this Hive. A synchronized Steward additionally sees only
her own managed Hives and granted capability names. With **Assign**, she can
route an outcome through Keeper and see queued or rejected delivery state
without seeing remote workers, repositories, terminals, or credentials.
Keeper sees bounded recent accepted and declined Steward routing, and an
accepted shared task names its public routing Steward. This audit view still
contains no remote worker, repository, terminal, provider session, or node
credential.
Browser acceptance uses route-local public fixture data so desktop and Android
layouts can be proved without changing the dogfood Keeper, Jira, membership,
or federation credentials.

Member departure checkpoint: a joined Hive can explicitly return to Personal
Hive mode only after Member-local outboxes and Keeper-owned shared authority are
clear. The Member freezes new shared mutations before its one outbound request;
the Keeper atomically rechecks ownership, stores a signed retry-stable receipt,
and ends the exact membership. A lost response leaves a visible, reload-safe
paused state and retries the same operation. Private workers, repositories,
provider conversations, settings, tasks, and Hive integrations remain local;
Apiary Jira bindings become Hive-owned and shared projections are removed only
after receipt verification.

Keeper-initiated removal: a Keeper can end one membership itself, naming the
member by Hive id rather than by the member's own federation credential, for a
Hive that has been reinstalled, decommissioned or lost — or whose credential has
simply lapsed, which alone was enough to make a member undepartable. It performs
the same transaction the member-initiated departure performs, refuses on the
same shared-work blockers, and writes the same signed receipt; the member honours
that receipt whenever it next connects, keeping all of its private work. Nothing
is pushed to the member and no connection is opened to it. ADR 0108.

## Platform and administration

| Capability | Decision | Rationale and intended direction |
|---|---|---|
| SQLite persistence | Keep/Redesign | Embedded source of truth with one owner, transactional migrations, backups, and integrity checks. The latest migration and declared schema ceiling share one named version, and a structural immediately-previous-schema test prevents an unreachable compiled step. Schema 136 also repairs the integrated schema-124 identity collision so a database already stamped by the former Ops migration cannot remain without terminal-control projection storage. ADR 0075 adds a shared in-process containment latch after confirmed runtime integrity damage, an owned opportunistic hourly probe, and database-independent health/attention reporting; verified offline recovery remains explicit. |
| Legacy migration | Redesign | Preview-first, versioned migration packages keep Legacy read-only during import. Open Legacy tasks exclude Jira and closed work; selected repository workers import sleeping with an explicit choice to resume exact provider conversations or start fresh. A second opt-in can replace the conversation on an already-configured matching worker, but only while she is sleeping; the prior Next conversation is retained for untouched rollback. The commit is atomic and provenanced, starts no workers, and remains reversible only while the batch is untouched. Exact Claude resume stages the matching local provider transcript into Swarm's isolated Claude profile without parsing or exposing its content; first wake repairs earlier imports and fails closed rather than silently starting fresh. A separate backed-up receipt finalization leaves transferred Legacy tasks visible but read-only rather than completed; no dual write is allowed. |
| Configuration UI | Redesign | Human-oriented settings grouped by outcome. Every rule about what happens without the operator (Queen autonomy, Queen releases, task reads, the check gate, terminal answers, and a read-only list of the workers holding raised access) is one Authority section; personal and device preferences are under You. Durable workers can be created, renamed, assigned an always-active policy, and ordered without path entry. Local Hive names and Keeper-owned Apiary names are editable public labels without changing durable identity, ownership, membership, or signing keys. The control room shows the current Hive plus Personal, Keeper, or Member context from that same private identity snapshot on desktop and mobile. No competing YAML/DB precedence after import. |
| CLI | Redesign | Installation, service, diagnostics, import/export, and automation only; normal operation remains web-first. |
| Self-update and restart | Redesign | Atomic update, compatibility check, worker preservation, health verification, and rollback. Development Settings refreshes working-copy detection while it remains open, so a newly pulled App/API revision becomes actionable without restarting the page; activation remains an explicit worker-preserving action. Release pruning also retains the release actually executed by a live terminal host, because future provider lifecycle hooks name that exact binary even after an unchanged engine is relinked to a newer App/API release. Since ADR 0110 an ordinary release — newer, on a Hive running a release rather than a working copy — downloads and installs itself once per release; a failed or refused attempt waits for the operator, and the Updates card offers the switch (on by default). Since ADR 0167 it installs once every worker is idle by the engine's own count, or while the operator is away, and "ordinary" is read from the downloaded release as its own `update` reads it: the same protocol, or an API that still drives the running engine, installs the app alone. A release that would swap the engine waits for the operator, except where the engine's idle update would take the swap: automatic install and the engine's idle-update switch on, an engine Swarm replaces on protocol 18 or later, and nothing its operator prepared. There, since ADR 0169, an automatic install prepares it, stopping nobody, and once every worker rests by the engine's admission Swarm stops them, swaps the API and the engine together, and brings each back; Swarm overrules none of the engine's refusals for it. An attempt that stopped workers and did not finish is not tried again by itself, the member reports `swap_waits_for_rest` or `swap_attempted`, and the Updates card says before it happens that the release restarts every worker by itself. It needs a Hive already running a release that contains it. Releases are listed under protocol 17 as well, oldest last, so Hives through 1.18.3, which judge from the manifest's number, install them too. A member reports whether its waiting engine update applies itself, and the Keeper's roster says "swaps by itself" only where it does. A member also reports where its last automatic install stopped, and the Keeper's roster shows that beside a member that is behind past its grace: workers busy, a release that would end sessions, a failed download or attempt, the switch off, or not yet seen. A Claude worker on an older Claude release than the one installed is moved onto it in place with `/restart`, once it is at rest with nothing running in the background, and is told to carry on if it had Active work; Claude workers connect to Remote Control only when the operator turns it on, because Claude refuses that restart while connected (ADR 0122). `/restart` is behind a Claude feature flag: while the terminal host reads it as off, or cannot read it and a worker answers that it has no such command, Swarm types nothing; a flag it can read is never overruled by an old answer on screen (ADR 0125). Those workers are then stopped and started by Swarm itself, one a pass, each once per release, at the same rest `/restart` waits for and under the engine update's stop rules: nobody at its terminal, nothing typed, a start admitted now, the engine settled, deliveries held. A session that answers "Unknown command" after Swarm's ask takes the same path once whatever the flag says. The worker keeps its tasks and resumes its conversation, and is told once it is back that its scheduled jobs are gone (ADR 0197). The provider update names the workers it means, on the Updates card and in its restart confirmation: each still on the older release, sorted into the ones Swarm moves itself, the ones Claude refused and the ones that need stopping. The rail's one line names up to three, then how many more. A waiting worker engine update applies by itself once every session is a Claude session at rest by the engine's own evidence: every turn accounted for by prompt id, nothing typed and unsent, no background task or scheduled job, the screen resting, and nobody holding the terminal. A run in progress counts as not resting, and Queen is stopped and brought back like any worker. One session that is not resting refuses the whole set before anything stops. A partial stop keeps the exact returns and is never repeated, and a lost answer is read back from what the engine left running. The worker engine card names what it is waiting for and who it stopped, carries the switch that turns it off (on by default; the operator's credential changes it), and Needs you shows a partial stop or a day's wait (ADR 0156). When the engine refuses one session for a turn count only a new session clears (a turn it saw start and not end, a lost count, hooks never seen, a failed turn, or a session cron) and Swarm reads that worker resting with nothing in the background, Swarm restarts that worker alone, once per waiting update, holding deliveries while it does; it tells the worker afterwards that its scheduled jobs are gone (ADR 0161). Admission names every session it refuses, and Swarm restarts every such worker on that same answer, so the update applies about a minute after every worker rests however many need it. The card lists each worker holding the update and what Swarm does about it or why it leaves it, and the engine logs which case lost a session's turn count (ADR 0162). Swarm no longer restarts a worker to have it checked: when every session the engine names is refused only for what it counted, and Swarm reads each resting with nothing typed at the prompt, Swarm stops them itself and asks the engine for the rest on the same pass, so the swap restarts every worker once; if anything else holds the update, Swarm stops nobody, and workers it stopped come back at once if the update cannot apply after all. The engine is asked every 15 seconds at most, and the card lists only what holds the update (ADR 0163). It never runs before the API listens or while swarm-package holds its lifecycle lock for an install, a reload or a swap, and a drain nothing owns any more is lifted so workers can start (ADR 0164). No worker pass runs before the API listens: the first one starts at once beside the listener, so asking Claude workers onto a new release cannot hold an install's health check up. The health wait follows the API process it started, going on up to 240 probes while that process stays up, and falling back to the ordinary 30 once it exits or is replaced. A rollback keeps the live database only when the database's schema before and after and both builds' migration versions (`swarmctl schema-version`) agree and the release it returns to has verified a copy, so the Hive's writes during the attempt stay. Otherwise it restores the pre-update copy as before, first keeping the database it replaces in the backups directory, at most three of them. A rollback onto a release older than `schema-version` always restores, and `swarm-package rollback` again refuses a database ahead of its target (ADR 0178). It needs an engine on protocol 18. A release whose API still drives the installed engine's protocol installs the app alone, leaves the terminal host and its workers running, and the engine follows from the worker engine card once; only a protocol the new API cannot drive still swaps both and ends every session. Hives in the field get the same, because their own apply-release hands the install to the new bundle. The first real app-first install is the next protocol change (ADR 0157). |
| Health/readiness/resource diagnostics | Keep/Redesign | First-class subsystem health and correlated traces from day one. ADR 0083 adds bounded, content-free system/temporary/Hive storage observations, Runtime warnings and diagnostic export; observation only, with rendered and live deployment acceptance pending. ADR 0091 adds private, bounded Queen finish history and Developer Dogfood build comparisons, verified against an ordinary live finish on September 9; run outcomes are not verified task productivity and broader orchestration metrics remain open. ADR 0204 times each coordination pass by why it ran, in memory for the last hour, and shows the timings in Developer Dogfood. It also stops a call's delivery pass that a later pass has covered, paces the supervisor's woken passes five seconds apart, logs a held delivery once per reason, and stops publishing a decision change on every held answer. Built and tested on a branch; the drop in passes, hold lines and decision events is measured only after release. |
| Authentication/password/passkeys | Redesign | Threat-model local, tunnel, and remote modes separately; least privilege by default. |
| OAuth provider for MCP | Redesign | Built for the confirmed journey: Claude's connector reaching the board at the Hive's public `/mcp` (`docs/39`). Discovery, dashboard sign-in and per-client consent issue a token; each client is listed and revocable in Settings → Connections, it acts through a worker-level profile of its own, so its writes are attributed to it and it cannot approve or assign. A connected tool files by intake (ADR 0126): the repository is optional, it can recommend a worker and record the source, it reads in full the tasks it filed, searches open work by title, and lists the workers work can go to. The operator connected Claude through it on 2026-10-25; board use through it has not been observed. |
| Global search | Keep/Redesign | Likely valuable across tasks, workers, messages, and decisions; validate scope. |
| OpenAPI documentation | Keep | Generate from accepted Rust contracts; also generate the React client. |

## Delivery tiers

The implementation sequence is:

1. Walking skeleton: terminal continuity, worker lifecycle, minimal task loop,
   local auth, persistence, diagnostics, update/recovery proof.
2. First core expansion: second provider, small coordination protocol, search,
   feedback, resource policy, and GitHub integration.
3. Deferred evaluation: Queen, groups, integrations, mobile/remote operation,
   pipelines, playbooks, and experimental automation.

No `Investigate`, `Defer`, or compound decision becomes an implementation
requirement until dogfooding resolves it. See `10-m0-evidence-review.md` for the
evidence and recommended cut.
