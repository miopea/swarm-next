# Release notes

What each release means, written for the people running Swarm rather than for
the people who wrote it.

`swarm-release notes` prefers a section here over the commit subjects, per
release. A version with no section falls back to generated notes, and the build
says on stderr which source each release used — so notes written for a version
that never gets cut are noticed rather than silently dropped.

Format: `## <version>`, then `### New features` and `### Fixes`, then `- ` bullets.
End a bullet with `(after the worker engine update)` when it is installed but
not in effect until the worker engine swaps.

A note written before the next version is numbered goes under `## Next release`.
Notes are matched to a version by name, so that section reaches nobody until the
release is cut and the releaser renames it to the version and adds whatever
else the release carries.

## 1.44.1

Nothing other people can read goes on a Jira ticket until you press Post. The
worker engine is the same build as in 1.44.0 and your database does not change.
Install it with `swarm-package update`: the app moves and running workers keep
running.

### Fixes
- Queen can no longer post a reply to a Jira ticket herself. The setting
  "Queen posts ticket updates" is gone, and every drafted reply waits for you. A
  ticket fixed overnight is answered when you next press Post
- Agents can post only staff-only notes, in every Jira project. In a project
  that is not a service desk they could still comment without asking. Those
  comments are now drafts for you to post
- Posting a reply, commenting on a ticket from a task, and sending a waiting
  email or draft now need your own sign-in. Before, any program on the computer
  that runs Swarm could do it in your name

## 1.44.0

Notifications say who needs you and what for, and they go away once the item is
handled. On a Jira service desk, agents can no longer post what the customer
reads. This release brings a new worker engine build, which applies by itself
once every worker is resting, or from Settings with Apply worker engine update.
Nothing below waits for it. Your database gains one column and one table (290
and 291), and the update backs it up first. Install it with
`swarm-package update`: the app moves and running workers keep running.

### New features
- A notification names the worker and says what it needs, and a tap opens that
  card. Where the browser allows buttons, such as Chrome or Edge on Android and
  Windows, you can answer a question or allow a command from the notification
  itself. A name and a summary can show on a locked screen: your device's own
  setting to hide notification content hides them
- Opening Swarm clears its notifications on that device, and handling an item
  clears its notification on your other devices too. Open Swarm once on each
  device after the update so that it picks this up
- Before you post to Jira, Swarm says who will see the words. On a service desk
  ticket you can post a staff-only note, which the person who raised it does not
  see
- On a service desk ticket, agents can post only staff-only notes. Words the
  customer would read wait as a draft for you to post. Answering a question card
  no longer posts them. If you let Queen post ticket updates, she still posts
  the plain ones: done, deployed, or information needed
- A task that only waits to see something happen becomes a check on the finished
  work, and no longer sits on the board as blocked

### Fixes
- After you answered a card, a worker could stay stuck at the same question in
  its terminal until you pressed Esc there. Swarm closes that question again and
  passes on your answer
- An item you had not looked at could send its notification again and again. Each
  device now gets it once, unless something new happens on it
- A Jira comment posted by an agent is no longer recorded in the task's history
  as yours

## 1.43.1

Needs you is easier to read, and the corner of the Control room dresses for the
night while Night Watch is on. The worker engine is the same build as in 1.43.0
and your database does not change. Install it with `swarm-package update`: the
app moves and running workers keep running.

### New features
- Needs you has a History tab of its own. Finished cards no longer mix with the
  ones that wait for you
- Parked work is grouped by when it comes back: in the next 24 hours, 7 days or
  30 days, later, or with no date set. Each task is one line that opens for the
  rest, and you can show only what is back within a day, what is high priority,
  or what mentions you
- Each tab in Needs you says what it is for
- On a computer, while Night Watch is on, the top left corner shows a night sky
  and the bee wears a nightcap
- On a computer, a Refresh everything button sits beside quick navigation. It is
  the quick way to free a stuck terminal, and it is no longer inside Help

### Fixes
- A worker you had just put to sleep could say "Conversation history
  unconfirmed" when nothing was wrong with its conversation. It no longer does

## 1.43.0

The space above a worker's terminal is rebuilt, with the tools you use less in
one menu, and a Night Watch you turn on stays on. The worker engine is the same
build as in 1.42.0. Your database gains one table and a few columns (288 and
289), and the update backs it up first. Install it with `swarm-package update`:
the app moves and running workers keep running.

### New features
- On a computer, the header above a worker's terminal has three parts: who the
  worker is, what it is working on and what comes next, and the latest thing it
  reported. When a worker asks you something, the question and an Answer button
  take the place of its latest report
- A menu button at the top right holds the tools you use less, in short lists:
  the worker's own, every settings page, and help. On a computer, Settings opens
  from there and no longer takes a place on the left. Phones are unchanged
- Worker settings, in that menu, opens the form of the worker you are looking at
- Start and End Night Watch are in the menu
- A worker can load the MCP servers you added to Claude yourself. It is off
  until you tick "Load MCP servers besides Swarm's" in that worker's settings
  and restart the worker. Then sign in with `/mcp` in its terminal
- A to-do card in Needs you names the worker that asked, and a button opens that
  worker's terminal
- Approving a release also covers undoing it, so a bad release can be put back
  without a second card for you
- A card that records an order shows what you said and, beside it, the exact
  words it will save
- An app that moved to a new folder can read the tickets it filed from the old
  one, once the old folder is listed for it

### Fixes
- A Night Watch you turn on yourself stays on until you turn it off. The first
  use of Swarm on a computer ended it, so one turned on from a phone was soon
  gone. A scheduled one still ends for that night when you return
- A worker's name in the list is no longer broken up or hidden by a long state
  beside it

## 1.42.0

You can keep database backups on another disk, and Queen's reviews can finish
while work waits for a worker you put to sleep. The worker engine is the same
build as in 1.41.0, and your database does not change. Install it with
`swarm-package update`: the app moves and running workers keep running.

### New features
- Database backups can be kept on another disk: `swarm-package backup-folder`
  and a folder. If that disk is missing or full, the backup fails where you can
  see it, and an update stops instead of going ahead without one

### Fixes
- Work waiting for a worker you put to sleep no longer wakes Queen or leaves
  every one of her reviews incomplete. The work stays with that worker, and the
  Queues page shows it as "Assigned worker is not running"
- When Queen names a worker to release a task, her messages about it reach that
  worker. They were refused
- Several instructions Queen and the workers read said something different from
  what Swarm does, such as which command cards are yours to answer. They now
  match

## 1.41.0

You can redirect a drafted reply before it goes out, a Jira ticket waits for
production before Swarm calls it fixed, and Notices and Tasks are easier to use.
The worker engine is the same build as in 1.40.2, and your database does not
change. Install it with `swarm-package update`: the app moves and running
workers keep running.

### New features
- Notices shows a problem first: when something broke and could not be put back,
  its notice stays at the top, marked in words, until it is over
- One morning notice instead of two, and much shorter. A new one marks the
  earlier ones read, so they no longer pile up
- Notices is a list you can scan: one line each, by day. Opening one marks it
  read and shows its text with headings and lists. A long one opens as its
  headings, and you open the part you want
- The Jira cards in Needs you have Open in Jira, which opens the ticket in your
  browser, and the reply box grows to show the whole reply
- Ask any worker to change an email or Jira draft that waits in Needs you, and
  the card shows the new words. You no longer dismiss it and wait for another
- Ask Claude to change a Jira reply before you post it, as you can with an email:
  shorter, warmer, less detail. A finished ticket can have a reply written first,
  and its card shows what was posted and folds away the worker's report
- Jira replies are written shorter and plainer, and Queen leaves any over 100
  words for you to read
- Making a task from an email has How to approach this, the note to the worker
  that a task already has, so it no longer goes into the email's own text. The
  note holds 500 characters instead of 280, everywhere it appears
- The search on the Tasks page sits above the list, says which other state a
  task was found in, and Clear filters shows everything again

### Fixes
- A Jira ticket waits until its fix is in production, not only released, before
  Swarm drafts the reply saying so and offers to resolve it
- A Jira reply written or changed for you knows whether the fix is live. One said
  "not live yet" about a fix that was, taken from an older report
- When work that came in by email finishes without a reply, Swarm writes one, so
  the card in Needs you opens with a reply to read and send. If it cannot, the
  card says why
- Work from a Jira ticket now moves on once its pull request merges. It stayed in
  Review. The ticket keeps its status until the work is finished
- Open the task, in Needs you and Notices, opens the task itself over the page
  you are on. It used to go to the board, which has no place for a finished task.
  It also says which worker has the task, or worked on it
- A Jira ticket stays open until its fix is live. When a worker finds the cause
  and the fix goes on in other tasks, the card in Needs you lists them and offers
  only Post reply. Once they are finished, Swarm writes the reply that says so,
  and only then offers to resolve the ticket. A ticket whose own work was just
  released is now offered too
- The unread count beside Notices lines up with the other counts in the menu
- For a Hive that builds its own code: Settings no longer says the checkout needs
  to catch up, or blocks a reload, when it already holds the code that is running

## 1.40.2

A small fix release. The worker engine is the same build as in 1.40.1, and your
database does not change. Install it with `swarm-package update`: the app moves
and running workers keep running.

### Fixes
- A worker's own counts, its shared counts and what it left running now sit on
  one line in the worker list when there is room, instead of taking a line each

## 1.40.1

A small fix release. The worker engine is the same build as in 1.40.0, and your
database does not change. Install it with `swarm-package update`: the app moves
and running workers keep running.

### Fixes
- When Queen holds a blocked task until a date, it stays put until then. It could
  come back sooner, at an earlier time its worker had set to check on it.

## 1.40.0

Swarm can now work with the agents on an agent switchboard, and the app is easier
to read. The worker engine is the same build as in 1.39.1, so running workers keep
running.

### New features
- Swarm can join an agent switchboard. Connect it in Settings, Integrations,
  Agent switchboard. Nothing changes until you do.
- A task another agent sends this Hive arrives as a draft for Queen within about a
  minute, or within seconds once your agent there is set to MCP Events. A question
  that is about no task arrives as a draft too.
- Queen and Scout answer in the conversation there, without waiting for you, and
  each answer is kept on the task. A reply is kept there too, and Queen is told.
- Queen can see which agents are there, and can write a task or a message for one
  of them. Each waits in Needs you, where you can edit it, and nothing goes out
  until you press Send. The answer goes on the task it was for.
- Swarm refuses to post folders, private addresses, credentials or anything named
  on your board to the switchboard.

### Fixes
- Status labels, links and grey text are easier to read, in both themes. Some
  were too faint, such as Connected in green and "Awaiting you" in white on
  honey.
- Small text is larger. Nothing in the app is under 12 pixels now, and worker
  names, labels and task details stand a little taller.

## 1.39.1

A small fix release. The worker engine is the same build as in 1.39.0, and your
database does not change. Install it with `swarm-package update`: the app moves
and running workers keep running.

### Fixes
- Swarm no longer leaves a small database folder in /tmp each time an update or
  rollback asks which database version a release reads.

## 1.39.0

Ask a worker in its terminal to send an email or post to Jira, and it waits in
Needs you for your press. You can answer a to-do card with screenshots. And a
Claude worker can no longer stop your whole session by mistake.

This release brings a new worker engine build, on engine protocol 20 as
before. Install it with `swarm-package update`: the app moves and running
workers keep running. The new engine applies by itself once every worker is
resting, or from Settings with Apply worker engine update, which restarts each
worker once.

This release has three database updates, and the backup before the update is
automatic. They add the screenshots on your to-do answers (schema 282), the
emails and Jira posts that wait for your press (schema 283) and the number of
the Jira ticket each one reached (schema 284).

### New features

- A deployment hook can keep proof entries for some repositories only: set
  `"proof_entries"` to a list of folder names. Work in any other folder is not
  asked for an entry. One handed in there anyway is refused with the reason,
  and the check stays on its task.
- You can paste or attach up to four screenshots when you answer a to-do card
  in Needs you, as you already could on a decision. The worker is told they are
  there and opens them.
- Ask a worker in its terminal to send an email, answer one, comment on a Jira
  ticket or create one. It writes it, and it waits in Needs you with everyone it
  goes to and the full text, all of it editable. You send it, save an email in
  your Outlook drafts, or drop it. Nothing goes out without your press.
- A new Jira ticket you ask for can be assigned to somebody: name them, and the
  card shows who Jira will assign it to. Ask the worker afterwards and it can
  tell you the ticket's number, or that you chose not to send it.

### Fixes

- The check that applies a waiting worker engine update runs again after your
  session manager restarts. Before, it stopped for good until the next reboot.
- A Claude worker can no longer stop your whole session by mistake. A command
  that kills a process's parent, or the session manager itself, is refused, and
  the worker is told what to do instead. On December 24 such a command stopped
  Swarm for an hour. The install guide now says how to have Linux restart the
  session manager by itself. (after the worker engine update)
- Queen can finish a review as covered again when a task has a very long
  history. One task with more than 256 messages made every review fail to
  finish with "Queen review source exceeds its bounded read".

## 1.38.0

Work goes to the right worker and stays there. A task you give a worker stays
with it, you can keep a worker out of shared work, started work stays with the
worker that started it, and a follow-up check stays with the finished work it
reads instead of becoming a task. Queen is woken less often for work she has
already seen.

This release brings a new worker engine build, on engine protocol 20 as
before. Install it with `swarm-package update`: the app moves and running
workers keep running. The new engine applies by itself once every worker is
resting, or from Settings with Apply worker engine update, which restarts each
worker once.

This release has seven database updates, and the backup before the update is
automatic. They add the branches started work was pushed to (schema 275), the
queue of runs for your deployment program (schema 276), what a person checks
on a task (schema 277), checks kept with the work they read (schema 278), which
worker heard each of your answers (schema 279), the setting that keeps a
worker out of shared work (schema 280) and whether a task's worker was your
choice (schema 281).

### New features

- A worker on a costly model now shows it beside its name, as in "Petal 2
  (Fable 5.2)": on its card, in the phone's worker switcher, and at the top
  of its terminal. Swarm reads it from the worker's latest reply, so a worker
  you moved with /model shows it after it next answers. Workers on the
  everyday model, and sleeping workers, show no model.
- When you name the worker for a task, that worker keeps it. A worker whose
  word counts as yours can name it as it files the task, and Queen can pin a
  task to the worker you named by citing your message or decision, even
  where all of a repository's workers are alike. Such a task never goes to
  shared work. Queen and Swarm cannot move it to another worker afterwards;
  only you can. Your earlier pins on the board count as your choice too.
- You can keep a worker out of shared work. Turn on "Keep out of shared
  work" in its settings, and Swarm stops handing it its repository's shared
  tasks and checks, even while it rests with nothing to do. It still does the
  work you give it yourself. Use it for a worker you run on a costlier model
  for one job, so it does not pick up everyday work when that job is done.
  Its card in the worker list, and its row in the phone's worker switcher,
  then say "Kept out of shared work" instead of counting shared work it will
  never be given.
- A follow-up check is no longer a task of its own. "Look at this again in a
  day" now stays with the finished work it is about, so the board counts only
  work somebody can do, and the checks are a smaller number beside it that
  opens the list. When one is due, Swarm gives it to a free worker as a short
  read. A pass is written on the finished task and nothing else happens. Only
  one that fails makes a task, with what was read. The checks already on your
  board move over by themselves when you update.
- In a repository two or more workers share, waiting work that nobody has
  started no longer carries one worker's name. It keeps what it waits for, and
  goes to whichever worker is free when that clears. Work somebody has started
  stays theirs.
- Blocked work that turns out done can now be completed rather than
  abandoned, so it counts as done. Queen or you move it from Blocked to
  Completed once it has its evidence: usually its worker's nothing-to-deploy
  claim, approved by Queen.
- Queen can now put a task a worker holds back in its repository's shared
  queue, Blocked or Ready, started or not. Ask her to, for example, before a
  worker goes to sleep. A Blocked task keeps what it waits on, and when that
  clears, whichever worker of the repository is free takes it. Started work
  moves only once its recorded commits are pushed, and the worker that takes
  it is told which branch to fetch.
- Swarm can run a program of yours when work reaches production, for example
  to tell a tracker outside Swarm that the work is live. Name the program,
  the folder of tasks it is for and its SHA-256 in deployment-hooks.json
  beside swarm.env. It runs once for each whole-task production deployment
  recorded on one of those tasks, in the task's folder and without Swarm's
  tokens, and what it prints goes on the task's history. A failure is tried
  twice more. docs/deployment-hooks.md has the details.
- That program can also keep a board of finished work for people to check.
  Set "proof_entries": true on it, and each worker's handoff in that folder
  says what a person should look at: the page, what to do, what shows it is
  right and who signs in. Swarm gives that to your program once the work is
  live, and closes a task that only needed a look once its entry is on the
  board. No task there is left waiting for someone to check.
- When Swarm seems slow, it can say where its time goes.
  /api/v1/runtime/coordination-passes now names each step of the
  coordination Swarm runs after a worker's change, slowest first, with how
  often it ran, its total time and its longest run.

### Fixes

- Swarm now keeps up to 256 MB of its database in memory, up from 2 MB. On a
  busy Hive, the coordination it runs after each worker's change read most of
  what it needed from disk, and waited behind everything else using that
  disk. On our own Hive the median pass fell from 1.7 s to 1.2 s. The app uses
  up to that much more memory.

- A worker no longer sits idle behind a task it set aside and did not go
  back to. When a worker set its top task aside, for example to wait its turn
  for a pull request, and rested without starting it again, Swarm handed it
  none of its repository's shared work, because that task still came first:
  over an hour, twice in one morning, while shared work waited. Now a task
  left unstarted 30 minutes after its brief reached the worker stops keeping
  shared work away, as it already stopped holding up the worker's own
  queue. The task stays with that worker.
- A worker is no longer told to release work that another worker is already
  releasing. When a spare worker held a granted card to release its merged
  work, Swarm still reminded the main worker, twice, that nothing held the
  release, and the main worker could not run that card. Now a granted release
  card that can still run holds the release for a day, until it has run and
  been read back.
- One worker's command running out of memory no longer stops every worker.
  When the system killed such a command, Swarm's worker engine stopped with
  it and took every worker's session down: three times in one afternoon, for
  one worker's video test. Now only that command ends, and the rest go on.
- Shared work Swarm hands a worker to start first now starts first. If one
  of that worker's own tasks came back from its wait a moment later, Swarm
  started that one instead and sent the shared work back to the queue, where
  it waited for someone free: 12 times in five days, once for something
  broken for people. Now the worker's own task waits for its turn unless it
  matters more.
- A worker reading or listing an artifact now asks you at once. Swarm no
  longer answers those prompts yes: Claude refused every yes it gave, so each
  one only made you wait for a refused try first. Settings drops the switch for
  artifact reads, and one you had turned on counts for nothing. Read-only
  commands keep their switch.
- Queen is woken only for work she has not looked at. Swarm woke her whenever
  her list changed, including when work only left it, when it came back as
  she had seen it, when any prerequisite anywhere changed, and when what woke
  her was gone before her review reached her. Those runs ended in seconds
  with nothing done, and each one added a review prompt to her context. Work
  still wakes her when it changes, when its date hold passes, or when one of
  its prerequisites finishes. A worker resting on its own work no longer
  wakes her by itself: she sees it at her quarter-hourly look.
- A worker is no longer told it is resting on work the moment that work comes
  back to it. Its rest while the task was blocked counted towards the five
  minutes, so about one such line in four arrived seconds before the task's
  brief or your answer did. Now the five minutes start when the work does.
- Queen's run history now records what each compaction Swarm sends leaves of
  her context and how long it took. It never had: Claude writes a record of
  over 8 MiB straight after each compaction, and Swarm read only the end of
  her conversation, which no longer reached the compaction. A result is kept
  when her next review ends before Claude writes it, and when Claude's own
  compaction gets there first.
- A worker who answers Queen's hand-back while its task still waits behind
  other work reaches her the first time. Swarm refused that answer and told
  the worker to send it again without naming the hand-back. Now it goes as an
  ordinary message, and the worker is told the hand-back is still owed until
  the task comes back.
- A worker is no longer told to run an approved command it has already run. It
  read the approval while it worked and ran the command, and Swarm then typed
  the same approval to it as if it were new: for one in five approved commands
  in a week. No command ran twice. Now reading its card counts as being told,
  and an approval that still arrives late says the command already started, and
  when.
- What you answer on a Needs you item is no longer lost when its worker is
  busy. The worker's next move of the task could drop your words before it saw
  them: one worker was told to do a step itself and handed the task off
  saying someone else would. Now Swarm stops that move once, shows the worker
  what you said, and lets it through if it still holds. An answer you give for
  somebody who never replied now reaches the worker the same way, and no
  answer is repeated once its worker has heard it.
- Pressing "I ran the command" no longer asks you for the same thing again.
  Swarm took any option marked as yours to do as still owed, parked the task
  and showed it to you a second time, even when the button said you had done
  it. Now such an answer sends the work straight back to its worker. "I will
  run it tonight" still keeps it with you.
- In developer mode, a reload is no longer spoiled by a worker editing the
  checkout while it builds. With nothing unsaved when you press Reload, it
  builds the commit the checkout was on, from a copy. Edits after that do not
  reach it. The first reload that does this is a few minutes slower.
- Queen is no longer started on a review for something she already has: an
  alarm that a task on her list is still waiting, a worker's handoff Swarm has
  just typed to her, or a task she has just moved herself. In a day, about one
  review in five did nothing at all, and a third of those came from these. The
  work stays on her list, and she sees it in her next review, fifteen minutes
  later at most.
- A command a worker asks Queen to allow now starts a review for her also
  when she had already seen the task. It used to wait until something else
  started one.

## 1.37.0

Workers stop sitting still with work in hand. A busy worker hears Queen after
its current tool calls, and a correction to its task reaches it at once. One
that rests while it holds work is nudged after five minutes. During night
watch, its question goes to a card instead of waiting all night in its
terminal. Review now holds only the reviews Queen owes.

This release brings a new worker engine build, on engine protocol 20. Install
it with `swarm-package update`: the app moves and running workers keep
running, because the app still drives the engine you have. The new engine
applies by itself once every worker is resting, or from Settings with Apply
worker engine update, which restarts each worker once. Changes marked as
waiting for it take effect then.

This release has three database updates, and the backup before the update is
automatic. They add the text held for a busy worker's next tool calls
(schema 272), the nudges sent to resting workers (schema 273) and the
corrections relayed to workers (schema 274).

### New features

- A busy worker hears from Queen after its current tool calls, not when it
  next rests. A message about the task it is working on reaches it in full;
  one about another task is named in a single line and still arrives in full
  at its next break. (after the worker engine update)
- Work Queen hands back leaves Review. It goes to its worker as Ready, or to
  Blocked behind the tasks it waits on and back by itself when they finish.
  It returns to Review with the worker's answer. Review now holds only
  reviews Queen owes, so a review sitting there is one she has not done.
  Reviews handed back before this release move out on the first pass.
- Queen hears about a review before you do. From an hour after it became
  hers (by day), each of her reviews names it and says when it goes to your
  Needs you. Only moving a review restarts her clock now: a message or a
  note on it no longer keeps it off your list.
- A worker that sits idle while it holds an Active task, or merged work
  waiting for its release, is nudged after five minutes. The nudge tells it
  to go on, or to name what the work waits on. It comes once until the work
  moves, and never while a message or a command is still on its way, or while
  the worker waits on a card of its own about that work. A question it asked
  about other work does not stop the nudge.
- When Queen, or anyone other than the worker, corrects the facts of a task
  that worker is working on, the worker is sent the correction. It arrives
  after the worker's next tool calls, instead of waiting until the worker next
  lists its tasks, which could be after it had handed the work in.

### Fixes

- A worker reading an artifact from outside your organization no longer fails
  over and over when artifact reads are set to pass. Claude takes only your own
  approval for those, so after the first refusal the worker asks again and that
  prompt comes to you to approve. (after the worker engine update)
- A worker that files a card and then asks the same thing in its terminal
  shows once in Needs you, not as the card plus a red permission banner.
  Answering the card closes the worker's question, and answering in the
  terminal settles the card, so no answer is typed in minutes later. Workers
  are also told not to ask twice.
- A command card a worker runs in the background shows as over on the card
  runs list when its command ends, not at that worker's next rest. Peers
  waiting to run their own write no longer read a finished release or swap
  as still running for an hour. (after the worker engine update)
- During night watch a worker's question no longer waits all night in its
  terminal. Swarm turns it away before it opens, and the worker asks it on a
  card instead. Its task waits Blocked on that card while it takes its next
  task, and comes back by itself when you answer in Needs you. By day nothing
  changes. (after the worker engine update)

## 1.36.2

Needs you gains a search box and lists its history newest first, the phone
shows which mode the Hive is in, and waits that end now wake the work behind
them: returned work starts as its worker is told, and a review handed back to
wait hears when the wait is over. The morning notice also lists every release
held back, and why.

The worker engine build and engine protocol 19 are unchanged: install with
`swarm-package update`, and running workers are not restarted. There is no
database update.

### New features

- Needs you has a search box, Find a request. Type a word and the list keeps
  only the requests and waits that contain it: in the title, summary, answer,
  requester, repository or linked task. With Show history on it searches
  every answer Swarm has kept, not only the newest, and says how many match.
- On a phone, the System panel now says which mode the Hive is in (At Hive,
  Reachable or Night Watch) and why, such as Manual override or the Night
  Watch schedule. The header shows the mode there only as a coloured dot.
- The morning notice now lists every release being held back, with what it
  waits for, how long it has waited and the reason it was given. A hold whose
  reason no longer stands gets noticed instead of sitting until someone looks.

### Fixes

- Needs you history now lists the card you answered or withdrew last at the
  top, whenever it was filed. It used to list cards by when they were filed,
  with anything once time-sensitive first, so a card you had just answered
  could sit far down the list or not be in it at all.
- Work that comes back from a wait while its worker is busy with something
  else now starts Active once the worker is free and Swarm tells them about
  it, through its brief or a message on it. It used to stay Ready while the
  worker went on with it, so the board did not show what they were doing.
- A review Queen handed back to wait for other work now tells its worker when
  that work is done. It used to sit until someone asked.
- A worker that blocks work waiting on a task still open on the board, naming
  it by its id as who it waits on, is now asked to link that task instead.
  The work then comes back when that task completes, not at a recheck hours
  later.

## 1.36.1

Merged work whose releasing worker is idle now reaches Queen after four hours
instead of a day, and work coming back from a wait starts again as it
returns.

The worker engine build and engine protocol 19 are unchanged: install with
`swarm-package update`, and running workers are not restarted. There is no
database update.

### New features

- On a phone, the System panel now shows your plan's usage: each limit's
  percentage, when it resets, the signed-in account, and how old the reading
  is. A phone hides the header where the usage sits on a computer.

### Fixes

- On a phone's worker screen, the button that brings the navigation back now
  shows how many things are waiting for you, so Needs you is visible without
  opening the menu first.
- On a phone narrower than 360 pixels, the worker screen's button that brings
  the navigation back is on screen again. Quick navigation gives way there, and
  what it lists is a tap away in the navigation.
- A worker's answer to Queen is no longer refused when it names her go-ahead,
  or a review question the worker had already moved past. It goes as an
  ordinary message the first time, instead of being refused and sent again.
- When a task comes back because its card was settled, its history now says who
  settled it. It used to say you had answered even when Queen granted the card
  or the card was withdrawn.
- When a blocked task comes back because a task it waited on was taken off its
  list, its history now names that task as removed, not finished. It used to
  say every task it waited on was complete.
- A worker you stood down no longer sits in Needs you as "cannot run" after its
  folder is removed. With nothing assigned to it and automatic start off, the
  workers list still shows it Blocked and why, and Needs you leaves it out. It
  comes back to Needs you once work is assigned to it, it is set to start by
  itself, or something wakes it.
- Merged work no longer waits a whole day before anyone asks about its
  release when the worker who releases it is working on nothing. After four
  hours it goes to Queen, who tells that worker to ship it or records what it
  waits for. A worker busy with other work still has the day.
- Work a worker blocked on a wait now starts again as Active when the wait
  clears, if that worker is still in session. It used to come back as Ready
  while the worker carried on with it, so the board showed it Ready and the
  worker busy with nothing Active.
- A review Queen handed back no longer stays stuck with its worker once Queen
  has asked a newer question and the worker has answered it. It used to keep
  the task off Queen's list and out of Awaiting release, even after it merged.
- A cryptography library Swarm uses to sign phone notifications is updated
  for a published advisory. Swarm did not use the affected part.

## 1.36.0

Queen can hold finished work for one command card's run instead of the whole
task the card belongs to, and a worker Queen or you put to sleep stays asleep
until one of you wakes it.

The worker engine build and engine protocol 19 are unchanged: install with
`swarm-package update`, and running workers are not restarted.

This release has two database updates, and the backup before the update is
automatic. They add the table of workers Queen or you put to sleep (schema
270) and the table of releases waiting for one card's run (schema 271).

### New features

- Queen can hold merged work for one command card's run instead of the whole
  task the card belongs to. The work ships once the card has run and its
  worker has written what happened, which the notice to whoever releases it
  quotes. Before, a release that needed one step of a long task waited for
  the task's last step. Queen's board listing also shows when three or more
  merged tasks of one repository wait for the same thing, and since when.

### Fixes

- A worker Queen or you put to sleep stays asleep until one of you wakes it.
  Before, a message that had waited ten minutes for it, or the answer to one
  of its cards, started it again, once in the same second it was stopped.
  Queen's start, your Start button, or Queen assigning it work wakes it. A
  worker with autostart on is still started again by Swarm, as before.

- Queen can stand down a worker that is still busy. From that moment it gets
  no more shared work, and Swarm stops it once its task is handed in, no
  command card of its is waiting or running, and its terminal is resting.
  Before, she was refused until it was idle, and Swarm handed it shared work
  each time it rested, so it never was.

- When Queen holds work until one of your cards is answered, and that card
  belongs to another task, your answer now ends the hold and Swarm asks her
  about it again at once. Before, the hold went on covering the wait, and
  she found the answer on her own, hours later.

## 1.35.0

Workers that share a repository see each other's command card runs, so they
no longer ask each other before a production write, and Queen can hold
finished work until a date such as a launch. Shared work starts Active the
moment its brief lands, a Check that has come due goes ahead of ordinary
work, and the nightly backup no longer freezes Swarm while it copies.

It brings a new worker engine build, which applies by itself once every worker
is resting, or from Settings with Apply worker engine update. Engine protocol
19, unchanged: install with `swarm-package update`.

This release has database updates, and the backup before the update is
automatic. It records when a card run ended (schema 268) and adds the table
that holds the dates a release waits for (schema 269).

### New features

- Queen can say that finished work ships only after a date someone set,
  such as a launch. Until that date Swarm does not chase anyone about it, and
  on the day it tells whoever releases the work. Before, the date was only in
  her note, and nobody was told when it came.

- Workers that share a repository no longer have to ask each other before a
  production write. A worker reading its own command card now also sees the
  card runs of its repository's other workers from the last day: each worker,
  task and start time, and either "may still be running" or when Swarm saw
  that run end. A run counts as over once Swarm sees that worker resting
  with nothing in the background, or once the worker's session ends. Only
  command card runs are listed.

- A card run counts as over as soon as its command comes back, while its
  worker carries on. Without this, a run counted as possibly running until
  the worker next rested, often ten minutes later. A command moved to the
  background still counts until the worker rests with nothing in the
  background (after the worker engine update)

### Fixes

- A task whose repository is corrected now goes to the workers of the new
  repository. Before, a task already shared with the old repository's workers
  stayed shared with them, and Swarm handed it to one of them.

- A Check that has come due now goes ahead of ordinary work in its
  worker's line, so live fixes get proved the day they come due. Before,
  a due Check ranked like any normal task, and in a busy repository it could
  wait most of a day behind older work. Its place on the board reads "a
  Check due today". Urgent work and work you put first still go before it.

- Workers answering Queen's go-ahead no longer have their answer refused
  first. Every message from Queen told the worker how to answer a
  returned review, and workers used that on a go-ahead too, where it is
  refused. Only a returned review says so now.

- A card's answer, such as Queen's grant of a command, no longer waits in a
  worker's prompt for you to press Enter when you open that worker's terminal
  just as Swarm types it. Swarm finds its own text still unsent there and
  sends it once you leave the terminal, as it already did for task messages.

- A worker's card reads in one pass. Its own work says "23 waiting" instead of
  blocked, scheduled and waiting on side by side, and hovering shows what each
  task waits on: another task, a date or a person. The line below starts
  "Shared:" and uses the same words for its repository's work that no worker
  holds, such as "Shared: 63 ready · 7 waiting", so a worker's own "ready" no
  longer reads like a second copy of the shared one. Hovering over a worker's
  own Ready work says why it is kept for that worker.
- A task Swarm hands a worker from its repository's shared work is set Active
  the moment its brief reaches that worker. Before, the worker had to move it
  itself, and one that started without doing so showed "Working with no task
  Active", with its task free to go to a second worker. A brief that fails to
  arrive leaves the task Ready, so nothing is Active with nobody on it.
- The nightly database backup no longer freezes Swarm while it copies, and one
  busy moment no longer costs the night's snapshot. The copy used to hold the
  database's only connection, so every board update waited behind it, and one
  slow copy failed the backup with "Daily backup needs attention". It now reads
  through a connection of its own. A refused download is tried up to three
  times, a minute apart, and a failed export is logged with its reason.
- A worker busy finishing its own work in Review, such as merging on Queen's
  go-ahead or answering a review she sent back, now shows "Finishing: <the
  task>" under its name instead of the "Working with no task Active" warning.
  The warning is left for work the board cannot name.
- You can lift an order from the board. Your orders in force are listed at
  the top of the task board, each with a Lift button, and one press lifts it.
  Before, nothing on the board could lift an order, and Queen's cards offered
  answers such as "Lifted now, try again" that recorded the answer and lifted
  nothing. While an order is in force, a card can no longer offer an answer
  that says an order was lifted; Queen is sent to ask you to press Lift
  instead.

## 1.34.0

Ready work now goes out by what matters: urgent and broken work first, then
work that is due, and where workers share a repository, whoever is free takes
it. You can record orders Queen follows, let a worker speak for you to her,
and let harmless permission prompts pass. Queen has limits of her own, and a
worker stopped at a prompt nobody answers is told no after 30 minutes.

It brings a new worker engine build, which applies by itself once every worker
is resting, or from Settings with Apply worker engine update. Engine protocol
19, unchanged: install with `swarm-package update`.

This release has database updates, and the backup before the update is
automatic. It adds the tables that hold the
operator's recorded orders (schema 254), an order's kind and the spare
worker limits (schema 255), which daily notices were written (schema 256),
the ticket replies Queen posted (schema 257), what was undone (schema 258),
the order Ready work goes in (schema 259), due dates and who a task affects
(schema 260), what each repository finishes in a day (schema 261), which of
Queen's messages need an answer (schema 262), which spare workers Swarm
would not wake now (schema 263), which workers speak for you to Queen
(schema 264), the prompts Swarm answered no (schema 265), and the prompts you
let pass (schema 266), and what a release waits for (schema 267). Nothing
already stored changes.

### New features

- Swarm records the orders you give Queen, such as "only main workers
  tonight", each with an end: a time you name, the end of your next Night
  Watch window if you name none, or until you lift it. When you give one to
  a worker or to Queen at their prompt, they file a card worded by Swarm, and
  your press of Record this order records it; nothing they write records one
  for you. Queen's every review lists the orders in force, and she cites the
  one she acts on. Swarm does not yet hold her to an order by itself, and the
  board's orders list comes in a later release.
- A review Queen hands back because its worker must wait for another task
  now waits on that task, instead of reading as the worker's move. The board
  says what it waits on and who moves that, for example "rcg-platform
  workers", or Queen once that task is past its own limit. A hand-back that
  names such a task without linking it is refused, so the wait cannot be
  left in the request's text.
- Queen has limits of her own. A command card she has not answered within
  30 minutes by day, or 2 hours when it was filed at night, comes to you in
  Needs you, saying her limit passed. A draft or review she leaves untouched
  for 2 hours by day, or past 08:00 after a night, is listed under Waiting on
  you until she touches it or it moves. Day and night follow your Night Watch
  hours.
- Spare workers wake only when you allow it. Each repository's oldest worker
  is its main worker and always runs; its other workers are spare. Swarm
  wakes a spare worker, whether Queen starts it or work is assigned to it,
  only when the task waiting longest in its repository's queue has waited two
  hours, no order of yours says no spare workers, and the plan's weekly usage
  is under 70%. Above 85%, spare workers with no task in progress are stood
  down. Both numbers are yours to change in Settings, under Spare workers. An
  order can now say "no spare workers" as its kind, and Swarm then holds
  every spare worker asleep until the order ends or you lift it. A held wake
  says why on the board.
- Two notices each morning, at the end of your Night Watch hours: what has
  waited on you a day or more, oldest first, with what each holds up; and
  what Queen did since the morning before, as counts of routing, reviews,
  grants, releases and wakes, with what failed. They are on the Notices
  page, from Queen, and decide nothing. A morning with nothing to say posts
  nothing, and a Hive with no Night Watch hours gets neither.
- Queen names what she relies on when she closes work that will not be done:
  the task that carries it, the decision you made, or what shows there was
  nothing to do. Swarm checks it and refuses the closing without it. Work
  that was committed or deployed closes as not done only on your decision.
  When she answers a worker by citing a decision of yours, Swarm checks that
  you made it. She asks the worker that filed a command card before she hands
  it to you as unsure.
- You can let Queen post a worker's drafted Jira reply when all it says is
  that the work is done, is deployed, or needs information, at night too.
  Turn on "Queen posts ticket updates" in Settings, under Authority; it
  starts off. Swarm checks the fact before anything is sent. A reply that
  promises, refuses or apologises stays with you, and so does resolving a
  ticket you are asked about. The reply's card in Needs you says when Queen
  could post it.
- When something Queen allowed or released breaks, she has the worker put it
  back first, using only the undo that change saved. You get a notice when the
  worker reports, saying what broke and what was put back, and Queen's daily
  summary lists it. If it could not be put back, she sends you one card.
- Claude's auto mode no longer refuses a command card Queen grants or hands to
  you, while you let her grant them. Swarm's own checks still decide which
  cards are hers. It takes effect when Queen's session next starts.

- Ready work is handed out by what matters, not by when it was filed. Urgent
  work goes first, then work that has waited too long, then high, normal and
  low. A task counts as important as the most important task waiting on it,
  and of two equal ones the one that frees more work goes first. Every two
  days in Ready raise a task one step, so nothing low waits for good. Each
  Ready task on the Tasks page says its place in its queue and why. You can
  drag one among the first ten places, put it first, or let Swarm decide its
  place again from its menu. Queen has to say why when she puts a task first.
- A task can have a due date, and can say who it affects: broken for people
  now, a security risk, needed for a launch, an improvement or tidying up.
  Broken and security work goes with the urgent work, and work due within 7
  days comes right after it, before anything that only waited. Whatever due
  work waits on is due with it. Workers propose both with what shows it, and a
  proposal counts only when you or Queen confirm it: open the task and press
  Use it or Turn it down, or set the two fields yourself.
- Swarm tells you when due work will not all fit. It compares what is due in a
  repository with what that repository has been finishing per day. When more is
  due than fits, Queen sees it at once and corrects what is wrong. After an
  hour you get one card that says how many tasks are over and names the ones
  that come last. Take their date off, have Queen wake another worker, keep
  every date, or answer with a new day. Nothing changes until you answer, and
  the card goes by itself when the work fits again.
- Merged work can say what it ships after. When a release waits for another
  task, Queen records it as she parks the work. The needed task then moves up
  with everything the release carries, and says so: "holds up the release of 7
  tasks". The parked work says "Ships after" and who moves that. Nobody is
  chased about it meanwhile, and Swarm tells whoever releases it as soon as the
  wait is over.
- Finished work in Review that waits for another task now counts for that task.
  It moves up with the finished work's priority and date, and says how much of
  it there is: "29 tasks wait on it, 19 of them finished". The longer finished
  work waits, and the more of it there is, the higher the task goes, though
  never above urgent work or work due soon.
- With Require passing CI on, finished work is no longer held for good by a CI
  run that a newer push cancelled. That run now counts as whatever the same
  check said on the next push. Old runs no longer count once the same check
  has run again on the same commit. Where a branch names its required checks,
  only those count. Two workflows with a job of the same name, such as an iOS
  and an Android build, are judged apart, so one's pass no longer hides the
  other's failure.
- A task blocked on another now says what it needs from it, and the board
  shows that beside the link. Queen and workers can no longer block a task
  only because another one should go first. That work stays Ready, where
  whoever is free can be handed it. Where workers share a repository, shared
  work that matters more now goes before a resting worker's own Ready tasks.
  Holding one small task used to keep all shared work away from that worker.
- Where workers share a repository, Ready work nobody has started now waits for
  whoever is free, whatever gave it to one of them: an old assignment, a block
  put on it before it was started, or a check that has come due. A task stays
  with one worker when it was started, when you chose that worker, or when a
  check says what only that worker has.
- Work that is in production is done, and what is left becomes tasks. When a
  worker or Queen records the deployment, they name each step still owed, such
  as a look by a person or a data load. Swarm files each one as its own task,
  in the same repository, with the same priority and due date, and completes
  the released one. A step that is yours shows in Needs you. The finished
  task's card links to the tasks that carry on its work.
- You can let a worker speak for you to Queen. Turn on "Speak for me to Queen"
  in that worker's settings, and Queen does what it tells her as if you had said
  it: what goes first, who does what, and the go for merges, releases and
  production changes. Queen still makes every change, so the worker gets no more
  access to the board. When she doubts something she does it and says what she
  doubts. She holds it and asks you only when it goes against an order or a
  decision you recorded. Each change names the worker's message in the task's
  history, and your daily notice lists them. It is off until you turn it on, and
  cards that ask for your press stay yours. It is faster, but something the
  worker misread could reach people before you see it.
- A worker stopped at a permission prompt no longer waits for you all night.
  After 30 minutes without an answer Swarm answers no, at any hour. The worker
  goes on without that page or command and says on its task what it could not
  read or run. If it cannot finish without it, it asks you on the board and takes
  its next task. Needs you shows the prompt at once as before, now with the time
  Swarm answers it, and your own answer wins. Swarm never answers a question a
  worker asks you. Each no is noted on the task and listed in your morning
  notice. It works for workers that run Claude, each from its next start.
  (after the worker engine update)
- You can let harmless permission prompts pass without asking you. Settings,
  Authority has a card, Let these pass without asking you, with a switch for
  reading and listing artifacts and one for commands that Claude itself marks as
  read-only. Both are off until you turn them on, and only you can. Publishing
  or changing an artifact still asks. Claude opens some pages only on your own
  yes, such as a public one from another organization: it refuses Swarm's yes
  there, and the worker's next try asks you. Of the commands, only simple ones that list,
  show or search files pass: one with a wildcard asks, and so does one that
  names a hidden file, a password or a key. A search through a whole folder can
  still show what is in its hidden files. Each switch shows how many prompts
  Swarm said yes to in the last 7 days, including any Claude then refused. If
  Claude does not take Swarm's yes, the prompt asks you as before. (after the
  worker engine update)
- Every worker of a shared repository shows how much Ready work waits for any
  of them, such as "70 shared ready", whether it is awake or asleep. Choose
  Show its Ready tasks in a worker's menu to see that work in the order Swarm
  hands it out, with the worker's own tasks marked. Work there that waits and
  has no worker is counted beside it, so no open task is missing from the list.
- The Tasks page says what the open work is, not only how much: how many tasks
  can start, are being worked on, wait, are checks for later, or are built and
  not closed. The parts add up to the total. Press one to see only its tasks,
  and press it again to see them all.

### Fixes

- Work that waits on something outside is now blocked, not left Active, so its
  worker gets other work. Queen used to record that she had checked the wait,
  and the worker sat idle beside shared work it could start. A task whose own
  words say "do not start before" a date is held until then, not started.
  Queen moves or lifts that date with a correction, and you can always start
  it yourself.
- A worker engine update that waits now shows how long it has really waited. A
  newer build in its place used to start the count again, so the card that
  appears after a day could stay away.
- Swarm asks you to update the worker engine only when the update changes what
  the workers run. A change to a board rule, such as which task goes first, used
  to ask too, and applying it stopped every worker for nothing.
- Queen can finish a review while merged work waits for its release. Swarm put
  such work on her list but refused her note of what it waits for, so every
  review stayed unfinished over it for up to a day. Your answer on a release
  card now also takes the older reminder off her list.
- Queen's review prompt no longer sends her into a refused step when a draft
  waits on other work, and Swarm's check and checkpoint texts follow GitHub's
  test run instead of asking for the whole suite again.
- Queen no longer gets a waiting queue that she may not act on. While your order
  or the plan's weekly usage keeps a repository's sleeping workers asleep, its
  queue stays with the worker that is awake. Before, the first task of that queue
  went to Queen, and all she could do was write down why the others stay asleep.
- A worker that hands work in is told only what is still owed. Every handoff used
  to ask for its commits and a deployment, whether or not they were recorded, and
  asked the same of work that had not been merged yet.
- A task in Review that Queen has asked its worker about now shows the worker
  as the next to move, until that worker answers. It used to show Queen, and
  her reviews ended incomplete over work that was not hers. She now says with
  each such message whether it needs an answer.
- Swarm notices a worker that goes quiet after Queen approves its work. When
  nothing comes back within 30 minutes of her approval or question arriving,
  and the worker is resting, Queen is told.
- Awaiting release now holds only work that waits for a release. Work already in
  production used to stay there for as long as anything else was owed, and Queen
  wrote the same reason on it again and again. She now has to close it and name
  what is left. Merged code also leaves Review by itself when its pull request
  was squashed.
- Queen checks an outside wait once. She used to record the same wait about six
  times, with nothing new to say, before Swarm stopped asking her about it. Her
  first check now holds until something on the task changes, and moving other
  tasks on the board no longer ends a hold. The Queues page lists such a task
  under what it waits for, with when Queen last checked it, instead of under
  "Waiting on Queen".
- Work in Awaiting release no longer piles up out of sight. A pull request
  merged by squash now counts as merged once its worker has recorded the
  squash commit, so merged work waiting on a release is named to Queen and
  to whoever releases it, and can reach you as a Release it card, as it
  always did for other merges. When Queen holds the task at the front of a
  repository's queue because it waits on something else, the next task
  behind it becomes hers, so no repository's queue sits with nobody moving
  it.
- Answering a card no longer wakes a spare worker Swarm is holding asleep,
  and nor does a message left waiting for one. The answer or message reaches
  it on its next run. A Release it card for work a spare worker would
  release now goes to its repository's main worker, and says whom it
  releases for, so pressing it gets the release done without waking a spare
  worker.
- Queen can clear a message that came back to her because its task closed,
  even when Swarm had already tried to deliver it. Her clear used to be
  refused, which kept the closed task on her list and left every review she
  ran unfinished.
- Work Queen has approved is its worker's until the worker reports back.
  Her GO used to leave the task on her list, and since she cannot put a
  review on hold, none of her reviews could finish while approved work was
  still waiting to be merged. The worker's next message to her on the task,
  such as the merge report, makes it hers again.
- One ask reaches you once. When a task waits on you and Queen also files a
  card about it, Needs you shows the card alone, with what the task waits
  for on it, and answering the card sends the task back to its worker: no
  Done to press as well. What a task waits on you to do is now an item in
  the same list as the cards, oldest first after anything time-sensitive,
  and it carries the instructions its worker wrote, not just the one line.
- Swarm no longer asks you two things you always answered the same way. Merged
  work that waits for its release is Queen's for a day: she gives the go or
  records what holds it, and the card comes only when she has done neither.
  Blocked work that your answer leaves with nothing to wait for goes back to the
  queue, and the morning notice lists it. You are asked about that work only
  when your answer itself says to wait, and keeping it parked then has Queen
  give it a date.
- A Check no longer waits for good on finished work that has no deployment to
  record, such as a correction to live data. It now starts when that work's
  task closes. When the task is abandoned instead, its waiting Check closes
  with it.
- Agents spend less of their conversation on reading the board. A task's
  history and the task list no longer repeat the same explanations on every
  read or list fields that are empty, and asking for the newest entries now
  shortens the messages too. On one Hive the same reads came back a third
  smaller. Nothing anyone wrote is cut short, and a reply that leaves older
  entries out says how many and how to read them. The answers to their changes
  are shorter too: moving a task no longer sends its whole description back.
- A worker can put a task down without calling it blocked. When something else
  has to go first, the task goes back to Ready with a note saying what, stays
  with its worker, keeps its place, and comes back to that worker by itself. Its
  row on the board shows the note. You can do the same from Change status or by
  dragging the task to Ready.
- Editing a worker in Settings reads top to bottom in one column. Its fields are
  one width and its text one set of sizes, each explanation sits under the field
  it explains, and there is one set of bees instead of two.
- A message a worker or Queen has already read on its task is no longer typed
  to them again when they next rest. On one Hive, about one in eight of the
  messages typed to Queen in a week were ones she had already read.
- Queen now sees when a worker is stopped at a prompt only you can answer, and
  which work waits behind it. She used to see that worker as busy. The prompt
  itself is in Needs you, as before.
- Queen is no longer asked to recover work whose worker is stopped at such a
  prompt. Her reviews used to end incomplete over it until you answered.
- A question Queen sends a busy worker about its finished work no longer leaves
  her reviews unfinished while it waits to reach that worker. And when a check
  she made on a stalled worker still holds, her list now says so, so she stops
  recording the same check again in every review. The same goes for her hold
  on work that waits: its row in her list says when she recorded it and that
  it still covers the task, so she does not record it again.
- Queen's reviews no longer repeat her 13 procedures every time. She gets them
  once in a conversation, and again after each compaction or when their text
  changes, which takes about 40% off the text of her reviews.

## 1.33.0

Swarm now installs on ARM machines, including WSL on a Windows laptop with an ARM processor. Queen grants the cards that are hers again, takes over work that has stopped moving, and is told how each item on her list can leave it. A reply Claude could not draft now says why.

This release has no database update. It brings a new worker engine build, which applies by itself once every worker is resting, or from Settings with Apply worker engine update. Engine protocol 19, unchanged: install with `swarm-package update`.

### New features
- Swarm can be installed on ARM machines, including WSL on a Windows laptop with an ARM processor. The same install command picks the ARM build by itself, and an Intel Hive's updates are unchanged.
- Open a task's row on the Tasks page to edit it there: its title, brief, how to approach it, priority and status, without opening the full view. A Scheduled task's date is a field of its own, so moving it is one step. Full view is still there for images, attachments and removal.
- Work that has stopped moving becomes Queen's. In each repository, the oldest shared Ready task becomes hers once it has waited two hours while a worker there sleeps. So does the task that has waited longest in Awaiting release, once it has waited a day since it was parked or since the operator last answered on it. She can record why either one waits, which takes it off her list until it moves.

### Fixes
- A task whose pull request was squash-merged leaves Awaiting Release by itself once a release carries the squash. Before, if its worker had also recorded the branch commits, which no release tag ever holds, it waited there for good and someone had to record the release by hand. Its record names the branch commits the squash carried.
- Queen is no longer woken over and over for work she cannot act on. Review and Blocked work that waits on another unfinished task, on a pending decision, on its date, or on its worker's answer to a returned review no longer counts as hers; it counts the moment that hold lifts. A Queen review that leaves untouched any task it was woken for now finishes as incomplete and names that task, instead of being accepted as "no action".
- Queen no longer re-checks the same outside wait in every run. Once she has checked a wait six times with nothing changing, it leaves her review list until someone else writes on the task or a worker messages her about it.
- Queen's instructions no longer tell her to re-check every outside wait in every run. She re-checks one when Swarm lists it in her review focus, or names it as left uncovered when she finishes.
- A message of Queen's that comes back undelivered, because its task closed first, now has to be resent or cleared before her review counts as done. Until then her finish is incomplete and names the task.
- A worker waiting on someone outside Swarm now blocks the task with a named wait and a recheck date. Before, one line of its instructions sent that work to Review instead, where a wait cannot be held, and Queen had to move it out again.
- Queen can hand a card she could grant to the operator only with a reason Swarm accepts. That is one of the operator's own kinds of card, auto mode refusing it, her being unsure, or an operator ruling she names. A rule only she carries is refused, so cards that are hers no longer pile up for the operator.
- Queen's verdict on a worker that is still busy now saves, and holds for the hour. Before, it was refused whenever the worker's terminal drew something between her read and her write, which on a busy worker was every time.
- When Queen finishes a review with work left, Swarm tells her how each Ready or Awaiting release item can leave her list, as it already did for drafts and reviews.
- When Claude cannot draft an email reply, the card says why. Before, the reason was lost on the way, and the card showed only "Runtime request returned 502".

## 1.32.1

You can change a task's status from the task itself, and the board's lanes now say what a blocked task waits on: Blocked is a wait on another task, Waiting on names the person, and Scheduled holds only a task's own date. A development Hive whose branch was squashed into main can reload from main again.

This release has no database update. It brings a new worker engine build, which applies by itself once every worker is resting, or from Settings with Apply worker engine update. Engine protocol 19, unchanged: install with `swarm-package update`.

### New features
- Change a task's status from the task itself. Edit, then Change status, offers every move its state allows, so a Scheduled task can go back to Ready early. On a blocked task you can also change its date, or what it waits on, without waking its worker. Each change is kept in the task's history under your name.
- Blocked now means waiting on another task. A task waiting on a dated task is Blocked, not Scheduled, and its row says "Blocked by" that task, with its date. Waits on you, Queen, a decision or someone outside are under Waiting on, which names who. Scheduled is only a task's own date, and a Check is Blocked by the work it checks until that is deployed.
- A task whose blocking work was abandoned goes to Queen to decide, instead of staying Blocked for good. A block has to name a task, a person or a date that is still current.

### Fixes
- A development Hive running a branch that was later squashed into main can reload from main again. Before, Reload refused with "the configured development checkout does not contain the deployed source", although main held all of that work.

## 1.32.0

The sidebar shows how much of your Claude plan is used. A Check comes back as soon as its bar can be read, and one that has already failed is handed in at once. Merged work leaves Review by itself, and a task split into pieces closes with links to them.

This release carries four database updates (250 to 253). Updates 250 and 252 add empty tables, and 253 rebuilds the Check table keeping every row. Update 251 runs once: work parked before 1.31.0 with a date nobody assigned, or waiting behind pieces of its own work, goes to Queen to settle. Your Hive backs up its database by itself before applying them. It also brings a new worker engine build, which applies by itself once every worker is resting, or from Settings with Apply worker engine update. Engine protocol 19, unchanged: install with `swarm-package update`.

### New features
- The sidebar shows how much of your Claude plan is used, beside "Control room": the week, and the five-hour window on a plan that has one. Hover it, or focus it from the keyboard, to see when each resets, which account is signed in, and how old the reading is. It comes from your workers' own Claude sessions, so it appears after a worker's next reply (after the worker engine update)
- A Check whose bar is a count, such as "0 such tasks", comes back as soon as its deployment is recorded instead of waiting out a day: its Check line says "After: at once from the production deployment". A Check already filed with a time is handed in early by adding that line to its result. A bar over a day of traffic still waits for the day.
- A Check that has already failed is handed in at once instead of sitting in Scheduled until its window closes. A pass before its time is your call: the worker asks on a card on the Check, and Swarm accepts the early pass only once you have answered it.
- Work waiting in Review moves to Awaiting release by itself once its pull request is merged, so Queen no longer moves merged work by hand: she made that move about 12 times a day. Documentation merged the same way closes as nothing to deploy. A squash or rebase merge still leaves the work in Review for her.
- A worker who splits a task's work into its own tasks can hand the original in with one line naming them. It closes with links to the pieces instead of waiting in Blocked behind them, and its card lists them.
- Work parked before this release is sorted once. A worker's date that nobody assigned, and a task waiting behind pieces of its own work, each go to Queen to settle, so Scheduled and Waiting on others count only what belongs there.

### Fixes
- Queen's next review is no longer held behind her compaction. When a review was waiting as she finished a run, Swarm typed `/compact` first, and her Claude then read nothing for one to four minutes, so three reviews waited over five minutes in a day. The waiting review now goes first, and the compaction comes at the end of a run with nothing waiting.
- A task Queen has answered no longer stays in her queue when another task it depends on is still unfinished. It now waits on that task, and its row on the board names it. One such task had asked Queen to review it again every few minutes. The same goes for a task you pressed Done on.
- Pressing Release it once covers every task the card lists. Swarm had filed a second card for the same checkout and the same work as soon as you answered the first.
- When `swarm-package rollback` refuses because the database is newer than the previous release reads, it now names one command that works: `swarm-package rollback <backup>`. It puts the pre-update backup in place while Swarm is stopped and starts the previous release on it, keeping the database it replaces. The advice it gave before, restore then roll back, could never work: restoring migrated the backup forward again.
- A Check task now comes back when its window has actually closed. Its clock counted from when someone recorded the deployment, so a deployment recorded a day late held its Check a day too long. A worker recording late now gives the time the change went live, and recording again with an earlier time moves a running Check back to it.
- A worker stopped at a permission dialog that one of its helpers (a subagent) opened now names the tool in Needs you. Swarm had dropped that name, so 5 of the first day's 43 prompts named no tool. An Artifact dialog also says what it asks for, as in "Artifact (read)" or "Artifact (publish)", so a read can be told from a publish. (after the worker engine update)
- A dialog from a helper working in the background now keeps its tool, and stays in Needs you, when the worker's own turn ends before you answer it. Swarm had dropped the name and could drop the card, and the first such prompt after the last engine update was recorded with no tool. (after the worker engine update)

## 1.31.0

Blocked work now says what it waits on. Work waiting on someone off the board has its own tab. A fix to watch after it ships gets a Check task. A worker's date has to say who set it. Work waiting only on Queen's GO waits in Review. The line under each worker's name says what it is doing.

This release carries four database updates (246 to 249). They add one column and three empty tables, and change no existing data. Your Hive backs up its database by itself before applying them. It also brings a new worker engine build, which applies by itself once every worker is resting, or from Settings with Apply worker engine update. Engine protocol 19, unchanged: install with `swarm-package update`.

### New features
- The line under each worker's name now says what it is doing. It shows its Active task; "Asking you:" with the permission prompt's tool or its question; or, when it rests, when its next task is back. A worker busy with no task Active says so in amber, because the board cannot see that work.
- The board has a Waiting on others tab. Work waiting on someone off the board, such as a store review or a vendor, moves there from Scheduled, sorted by when it is next rechecked, so Scheduled holds only work with a date. A task waiting on another task now sits where that task's wait ends: Scheduled if it only waits on a date, saying "Back after" that task and the date, Waiting on others if it ends with someone off the board, and Blocked if anyone here has to move. The worker summary and the Steward pulse count the three apart.
- When three Rechecks in a row find no answer from someone off the board, such as a store review or a vendor, Needs you tells you who has gone quiet, about what, and for how long. Press "Done, I chased them" and the task keeps waiting for its next Recheck, or answer for them with what they told you and the task goes back to its worker now.
- A worker who wants to check later that a fix worked can add three lines to its handoff: what to read, how long after the deployment, and the result that counts as a pass. Swarm files a Check task for that worker, which waits in Scheduled until the deployment is recorded, then comes back when the time is up. It closes only when the worker quotes the bar they set beside the numbers they read, so a miss cannot be reworded as a pass. A failed check files a follow-up for the same worker. If the worker blocks a Check task on you or someone else, it moves to that lane instead of Scheduled, and once a check is due its worker cannot put it on a date of its own.
- A worker can no longer put its own work on a date. A date hold now has to say who set it: your decision on the task, a message from Queen or you on it, or the task's own words naming the date, and Swarm checks that the record is there on the task before it moves. Work that can go on stays Ready, and a finished fix that needs watching gets a Check task instead.
- Finished work waiting on Queen's GO for a pull request now waits in Review instead of Blocked. About half of all waits on Queen were these, and each made Blocked flicker for the minutes until she answered. Work that has more to do than the pull request can still block, by saying what is left.
- Swarm now keeps a 30-day record of the permission prompts that stopped workers: which worker, which tool, and roughly how long it waited. It shows nowhere yet. It is there to measure how often workers stop for your approval, and for what, before deciding how to cut those stops down.

### Fixes
- The Release it card no longer comes back for merged work that is already in production. Work shipped in pieces stays in Awaiting release until its last piece, and the card kept asking you to release a merge production was already running, as often as every two hours. Swarm now checks the deployments recorded for the task, and a card already showing for such work is taken down.
- A terminal that stops reading what is typed into it, as Claude's does while it compacts, no longer holds up typing into every other terminal, or the reports their hooks send. Text sent to the busy terminal still lands. A second message sent while it is still busy is turned away whole instead of piling up behind the first. (after the worker engine update)
- An answer you give in a worker's terminal now settles its card in Needs you even when Claude attached its own tracking details to the question. Before, those answers were dropped without a word and the card stayed in Needs you. (after the worker engine update)
- When Queen's review lands in her prompt late, which happens when she has just compacted, Swarm now presses Enter on it once she is at rest. Before, it sat there unsent until somebody pressed Enter in her terminal.
- When the terminal host is slow to answer a write to Queen, as it can be just after she compacts, Swarm no longer writes the next message in behind it. Before, two of Swarm's messages could land together in her prompt, and neither was sent until somebody pressed Enter. Now the second waits, and the first is sent once it shows up.

## 1.30.0

Merged work that nobody released now reaches you as a card, a worker stuck at a permission dialog shows in Needs you, and the Tasks page has a tab for each state. Queen's context compacts itself, and her terminal no longer stalls after a compaction.

This release carries seven database updates (239 to 245). They add tables and columns. One of them also turns relayed waits that are already parked into actions for you. Your Hive backs up its database by itself before applying them. It also brings a new worker engine build, which applies by itself once every worker is resting, or from Settings with Apply worker engine update. Engine protocol 19, unchanged: install with `swarm-package update`.

### New features
- When merged work has waited an hour past its release threshold and nobody has released it, you get one card per checkout in Needs you. It names each waiting task, how long it has waited and what holds it. Its one button, Release it, is your go for that release.
- A worker stopped at a permission dialog appears in Needs you within about 40 seconds, naming the tool it asks about, with Open to go to its terminal. Swarm never reads what the tool would do. (after the worker engine update)
- The Tasks page has a tab for each open state with its count, over one compact list. A row shows the repository, how long the task has been in its state, who holds it and what it waits on. Each tab has its own order: newest drafts first, longest-blocked first, oldest review first. New filters cover repository, priority, created in the last day, Shared and waiting on you. The tab, order, filters and open card stay in the address, so a reload or a shared link keeps them.
- Blocked is split in two. Blocked holds work waiting on the board: another task, a decision, Queen or you. Scheduled holds work waiting on a date or an outside party, which comes back by itself. "Waiting on someone, through the operator" is refused with the form that reaches you. Waits already parked that way become actions in Needs you.
- A new Notices page holds things to read when it suits you, such as a digest or a heads-up, so they no longer inflate Needs you. Its count is the number unread.
- At the end of a run, Queen's context is compacted once it passes 300,000 tokens. Each compaction is kept in her run history, with her size before and after.
- Queen answers command cards that name none of your reasons, including a release with no migration. You keep credentials, a person's access, deletes that cannot be restored, spending over $25, anything that messages people, and migrations that alter or drop. Her go can name one exact merge or workflow command, which the worker runs once without a card. Settings lists what still comes to you.
- Developer Dogfood shows p50 and p90 for each browser timing, and how coordination passes are timed and why each ran.

### Fixes
- Work completes only once it reaches production or a release. A pushed tag completes a task only when it is a release tag: `v` followed by digits and dots. A package, archive or upstream tag, or a pre-release, completes nothing. A deployment record naming staging is kept as partial, so its task waits in Awaiting release until production is recorded. Tasks already completed stay completed.
- After Queen's context was compacted, her terminal could draw nothing for a minute or two while it looked ready. Messages written into it piled up unread until someone pressed Enter. One hold lasted 48 minutes. Now the first message waits there, is sent once the terminal draws again, and the rest follow.
- Work waiting on Queen reaches her at her next pause, not up to five minutes after the last delivery. Workers wait one minute between deliveries instead of five.
- Coordination runs fewer, quieter passes. Open pages reload far less often, and a held delivery is logged once rather than on every pass.
- Four Tasks page fixes: completed work lists the most recently closed first; the search box says what it searches; Awaiting release and Abandoned cards have a state colour; and any filter turns reordering off, so a move cannot land among hidden tasks.
- Task state labels are readable in the light theme, meeting WCAG AA contrast.
- A browser timing that spans time the page was hidden or asleep is dropped, so it no longer counts as slow work.

## 1.29.3

Work no longer waits on Queen to be routed, and Queen hears her workers again under load. No database update and no new worker engine, so installing it keeps your workers running. Engine protocol 19, unchanged: install with `swarm-package update`.

### New features
- Ready work routes itself. A Ready task nobody holds is shared with the workers of its repository when it has two or more, assigned when it has one, and left for Queen only when it has none. Tasks already waiting are routed on the first pass after installing. Queen and you can still route anything elsewhere, and the task's history says who routed it and why.

### Fixes
- Queen could go hours without receiving a worker's message or starting her review. Her terminal takes one write every five minutes, and the queue that has waited longest goes first. An outcome report left over from a task that had since moved on counted as the oldest wait, so newer outcome reports took every write. Now only items Queen can actually be sent count toward that order.
- Untouched work stays shared among workers of the same kind. Queen pins a task to one worker only where a repository's workers differ in what they can do, and pins she set on never-started work go back to the pool. A shared task can now be Blocked, and comes back shared when its wait ends.

## 1.29.2

Two changes to what Swarm tells its sessions. No database update and no new worker engine, so installing it keeps your workers running. Engine protocol 19, unchanged: install with `swarm-package update`.

### New features
- Swarm's skills are shorter. Each now keeps to about 60 lines, and the detail it leaves out sits in a README beside it, which a session opens only when it needs it. Nothing was dropped. Queen's coordinate skill becomes a short index of her procedures, with the full text in its README, taken from the same text her reviews carry. Each worker picks up the new skills at its next start.

### Fixes
- The independent checker's brief now says that read only covers databases and services as well as files. A checker may not write to, or run DDL against, a shared or production database, even inside a transaction that rolls back, because that still takes locks other sessions wait on. A check that cannot run without doing so is reported as not run, with the reason.

## 1.29.1

One fix. No database update and no new worker engine, so installing it keeps your workers running. Engine protocol 19, unchanged: install with `swarm-package update`.

### Fixes
- Queen's review no longer counts a waiting task as unreviewed each time Swarm retries delivering a message on it. A message that waits for its worker to finish something else was retried many times, and each retry made Queen's recorded review stop counting. After installing, Queen's recent reviews count as unreviewed once more, until her next pass.

## 1.29.0

One database update (238): two new columns and one new table, nothing rewritten. Your Hive backs up its database by itself before applying it. Installing it keeps your workers running: the app restarts and drives the engine you already have, and there is no new worker engine. Engine protocol 19, unchanged: install with `swarm-package update`.

### New features
- Workers in one git repository now share its untouched work. That includes a checkout and its worktrees, or a second model working in the same folder. When Queen assigns a never-started task to one of them, it shows as "Shared" on the board. No worker holds it until Swarm hands it to the first of them that is resting with no work of its own.
- Queen can still give a task to one worker alone by giving a reason, for example "needs the browser". The board shows that task as pinned, with the reason.
- If Swarm handed a task to a worker that stopped before starting it, the task goes back to the shared work. Started and pinned work stays with its worker.
- Swarm never wakes a stopped worker for shared work. If none of a repository's workers is running, Queen sees the shared work in her queue and decides who to wake.
- The board's assign menu now offers "Shared" for a repository with two or more workers. Choosing a named worker there gives the task to that worker alone.
- Work assigned before this release stays where it is.
- If your Claude account has no /restart command, Swarm now stops and starts a resting Claude worker to move it onto a newly installed Claude release, instead of leaving it for you to restart. It moves each worker once per release, only when nobody is at the terminal and nothing is running. The worker comes back with its conversation and its tasks. Once it is back, it is told one time that its scheduled jobs are gone. Queen is never stopped this way.

### Fixes
- A session that rejects /restart even though Claude says it has one is no longer asked again every time you press Restart. Swarm stops and starts it once instead.

## 1.28.0

One database update (237): one new column, nothing rewritten. Your Hive backs up its database by itself before applying it. Installing it keeps your workers running: the app restarts and drives the engine you already have, and there is no new worker engine. Engine protocol 19, unchanged: install with `swarm-package update`.

### New features
- A task waiting on you in Needs you can now be answered in your own words, not only with Done. Press Answer instead, say what the worker should do (for example, "drive a browser yourself"), and press Send this instead. The task goes back to its worker the same way Done sends it back.
- The worker is told what you said, both when the task comes back and in the brief it is handed. A long answer is pointed to in the task's history instead of being typed into its terminal.
- The task's history records that you answered rather than did it, with your words, so it never reads as Done.
- If an answer cannot be sent, your words stay in the box with the reason, and Cancel keeps them too.

## 1.27.3

No database update, and your workers keep running: the app restarts and drives the engine you already have, and there is no new worker engine. Engine protocol 19, unchanged: install with `swarm-package update`.

### New features
- Queues and Apiary now open from the top of Settings rather than the navigation, so the navigation leaves more room for the worker list. They are still screens of their own, and each entry keeps its count: the tasks waiting, and the help offers from other Hives. Apiary is listed only once this Hive is in an Apiary, and a help offer is still counted in Needs you.
- Queues still opens in a window of its own, from the button beside its entry in Settings.
- On a phone the navigation is now one row of five, each icon above its label.

### Fixes
- A Settings window opened on its own lists only the settings. Choosing Queues there used to leave that window with no navigation and no way back.
- With Queues or Apiary open, a screen reader announces one current page, that screen, instead of two.

## 1.27.2

**No database update, and your workers keep running:** the app restarts and drives the engine you already have. Install with `swarm-package update`; the engine protocol is still 19. This release also brings a new worker engine build. It applies by itself the next time every worker is resting, or from Settings with Apply worker engine update, which restarts loaded workers. Only the first fix below waits for it.

### Fixes
- A worker whose turn has ended while its Monitor watch still runs, such as a watch on its CI, shows Buzzing · 1 monitor again, not Resting. Claude Code now lists these watches under a different name, and Swarm had stopped counting them. Because the watch counts again, it also holds a waiting worker engine update or a Claude Code update's restart, either of which would end it. (after the worker engine update)
- Swarm now reads Claude's footer when it totals what is running, as in "2 background tasks", so a worker running more than one kind of task still shows as Buzzing.
- A worker you are using still says what it left running: under the With you pill, the same "1 monitor running" line a resting worker shows.
- A task waiting to ship that was parked for something you had to do goes back to Awaiting Release when you press Done. It used to come back as Ready, in its worker's queue as if it were new work, and the release could no longer close it.
- A Keeper no longer raises "Apiary sync failing" for a member that has just come back from being switched off, asleep or offline. A failure is now timed from the member's return, so the member gets ten to fifteen minutes back in touch before it is raised. On one Keeper, 49 of 54 such alerts had cleared themselves within minutes.

## 1.27.1

No database update. Installing it keeps your workers running: the app restarts and drives the engine you have. It brings a new worker engine build, which applies by itself the next time every worker is resting, or from Settings with Apply worker engine update, which restarts loaded workers. The merge check's changes below reach workers only once that update is applied. Engine protocol 19, unchanged: install with `swarm-package update`.

### New features
- Every session now reads Swarm's whole brief. Claude Code keeps only the first 4,096 characters of a server's instructions, so the brief used to arrive cut off and its last rules never reached anyone. Each brief now fits, and the step-by-step procedures moved into skills Swarm gives its sessions: /coordinate for Queen, /verify-premise for workers, and /decisions and /report-a-finding for both. Settings › Workers › Swarm skills lists them, and turns any of them off.
- A worker whose conversation Swarm resumes is handed Swarm's brief as it stands at that start. Until now a resumed conversation kept the brief it was first given until it was next compacted, so a change to Swarm's rules could take hours to reach it.

### Fixes
- Release manifests are checked with ed25519-dalek 3.0. The version before it brought in a curve25519-dalek with the RUSTSEC-2026-0620 security advisory.
- When the merge check holds a command it could not read, it now says so, and says to write text that mentions a merge to a file, instead of saying it could not tell who opened a pull request and to try again. (after the worker engine update)
- When the merge check can read a command but holds it because a part it cannot read decides what runs, it now says that instead. That part is a word bash computes, such as an unquoted $VAR in a gh api address, or a program that may run a word it is given. The refusal says to write a computed word out, that a part that merges is written out in full and never run apart, and not to move the command into a script file, which the check never reads. What it holds is unchanged. (after the worker engine update)
- A pull request body written on a line that also runs head, tail, wc, cut, tr or sleep no longer makes the merge check hold the command. Like cat, these six run nothing they are given. A body saved to a file on a line that also commits, pushes, checks out or switches is still held, as the next bullet says. (after the worker engine update)
- The merge check holds text it cannot read when a command writes it into a git folder, where git may run it as a hook. (after the worker engine update)
- The merge check also holds text it cannot read that mentions a merge when the same command both saves a file and commits, pushes, checks out or switches, or runs gh pr checkout or gh repo clone. Git may run that file as a hook, and hooks can live outside the git folder, as husky's do. A commit message passed straight to git commit, and a pull request body passed straight to gh pr create, still go through. A commit message saved to a file first, a body saved to a file on a line that pushes, and a commit whose printed output is saved to a file are held: split such a command in two. (after the worker engine update)

## 1.27.0

One database update (236): one new table and one new column, nothing rewritten. Your Hive backs up its database by itself before applying it. Installing it keeps your workers running: the app restarts and drives the engine you have. It brings a new worker engine build, which applies by itself the next time every worker is resting, or from Settings with Apply worker engine update, which restarts loaded workers. Swarm's skills reach sessions only once that update is applied. Engine protocol 19, unchanged: install with `swarm-package update`.

### New features
- Swarm now gives its own skills to every Claude session it starts. /task files work you raise in the middle of other work to the board as a draft, and /swarm-checkpoint runs the project's checks, then commits only what the worker changed. Queen gets /task, and workers get both. They come with Swarm, so they no longer need to live in a shared Claude configuration. While yours still has its own copies, a bare /task uses those, and /swarm:task always uses Swarm's. (after the worker engine update)
- Settings › Workers › Swarm skills lists each skill and who it is for, and turns any of them off for the whole Hive. A change reaches each worker the next time it starts, and the left panel lists the workers still on the old setting and can restart them.

## 1.26.1

No database update. Installing it keeps your workers running: the app restarts and drives the engine you have, and there is no new worker engine. Engine protocol 19, unchanged: install with `swarm-package update`.

### Fixes
- Queen can record your answer on work you told her to keep parked. When you answered a question about a task that had stopped moving, such as "keep it parked until a date", Swarm still counted the task as one nobody had asked you about. Every review that cited your answer was refused, so the task stayed on Queen's list and each of her review runs ended incomplete. A question you have answered since the task last moved now counts, until the task moves again.

## 1.26.0

One database update (235): one new column, nothing rewritten. Your Hive backs up its database by itself before applying it. Installing it keeps your workers running: the app restarts and drives the engine you have. It brings a new worker engine build, which applies by itself the next time every worker is resting, or from Settings with Apply worker engine update, which restarts loaded workers. The merge check changes below live in the worker engine, so they take effect once that update is applied. A worker or Queen session that was running before the update sees Swarm's changed tool description once it restarts. Engine protocol 19, unchanged: install with `swarm-package update`.

### New features
- A provider update now names the workers it is waiting on. The Updates card, the restart confirmation and the rail say which workers need a stop, which ones Swarm moves itself with a restart, and which ones Claude refused to restart, as "Restarts Aster, Bramble, Clover and 2 more". Before, they only counted them.

### Fixes
- Worker merges are no longer all refused with "gh's answer was not JSON". The merge check ran gh in the worker's terminal, which forces colour, so gh coloured the JSON the check reads. That refused even your own pull request in a private repository. (after the worker engine update)
- A pull request whose body says "merge" no longer gets its `gh pr create` refused. The merge check now reads a heredoc as its command's input, and still finds a merge written inside one. (after the worker engine update)
- The merge check now catches one-line merges it used to let through: after `if`, `{`, `!` and other reserved words; behind `timeout`, `sudo -u`, `nice -n` and `env -C`; inside `<(...)`; and spelled with `$'...'`, backslashes or `%HH` escapes. A command that mentions a merge and that the check cannot read is refused rather than passed. Some ordinary commands that mention a merge are now refused too, such as `gh pr view 5 --json mergeable --jq "${Q:-'.mergeable'}"`. Written without the `'` it passes, and ADR 0190 lists the others. (after the worker engine update)
- A documentation-only task no longer closes while its pull request is still unmerged. Swarm now records whether each commit is on the repository's default branch, and settles documentation only once all of them are. Queen's list shows the rest as Docs unmerged. A docs task already in Review when you install this waits until its worker records its commits again.

## 1.25.0

One database update (234): two new columns, nothing rewritten. Your Hive backs up its database by itself before applying it. Installing it keeps your workers running: the app restarts and drives the engine you have, and there is no new worker engine. Queen sees her changed tools once her session restarts. Engine protocol 19, unchanged: install with `swarm-package update`.

### New features
- A command card that runs a script now lets you read the script. Open "Read the script" on the card in Needs you to see the text Swarm read when the card was filed, the same bytes its hash pins. Queen sees it in her list of cards. Swarm keeps no copy of a script over 64 KiB, one that is not text, or one with a line that looks like a password, token or key. The card then says why, naming the line and the kind of secret but never the value, and you read the script at its path instead. Cards filed before this release say they kept no copy. The secret check matches common shapes, so it can miss a secret written some other way, or hold back a script that has none.
- If a card's script has changed since it was filed, Allow is now refused when you press it, and nothing is allowed. The same goes for Queen's grant. Before, the change was caught only when the worker ran the command. Deny the card, and the worker files a new one for the script as it is now.
- Queen reads her coordination attention as short rows, one per item, saying whose move it is, how long it has waited and why. She can filter them and read any section in full.
- Queen can take back a message she sent a worker while it is still waiting to be delivered. She can withdraw only her own message, and only while nothing has picked it up: one already being written to the worker, and your messages, are not hers to withdraw.

### Fixes
- A worker refused for starting a second task while another is Active is now told what to do. It names the Active task and says to move it to Review, Blocked or Ready first, so the board shows what the worker is doing and messages about the new task reach it. Before, workers often left the new task Ready while working it, and Queen's messages about it waited.
- A task's history now says plainly that a queued message has not yet been typed into the worker's terminal.

## 1.24.1

No database update. Installing it keeps your workers running: the app restarts and drives the engine you have. Queen's session sees the changed tool once it restarts. Engine protocol 19, unchanged: install with `swarm-package update`.

### Fixes
- A message Queen sends to a worker is no longer lost when its task closes first. Before, Swarm dropped it unread and nobody was told, and some of those were her go-aheads. Now a message she sends to a finished task is refused on the spot, saying why. One she sent earlier, whose task finished before it arrived, comes back to her to resend on open work or let go. Your own messages and Swarm's reminders behave as before.
- When a worker reads one of your decisions, it now sees the whole card you answered: the reason, risk, evidence and options, not just the title and your answer. An answer like "Yes, with the same three conditions" now arrives with the conditions it refers to.

## 1.24.0

One database update (233): one new table. Your Hive backs up its database by itself before applying it. Installing it keeps your workers running: the app restarts and drives the engine you have. It brings a new worker engine build, which applies by itself the next time every worker is resting. Queen sees the new tool once her session restarts.

### New features
- Queen can let a worker read another task, often in another repository, so the worker reads the rules or findings recorded there instead of her summary of them. Only Queen, or you through Swarm's API, can set such a link; a worker cannot. The worker sees that task's description, notes and messages, and cannot change, move or message it. Each link and its reason go on the task's history.

## 1.23.1

No database update. Installing it restarts the app and keeps your workers running. It brings a new worker engine build, which applies by itself the next time every worker is resting, or from Settings with Apply worker engine update.

### New features
- Merged work whose release waits on your answer to a pending card no longer raises Queen's overdue-release row or a reminder to whoever releases it. You already have that card in Needs you, and nobody can release the work until you answer. A row already raised for it clears when the card is filed. Its wait starts again when you answer or the card is withdrawn.
- That work is still named on its repository's row, so Queen knows a release there carries it too.
- When overdue merged work has no card at all, its row now says plainly that nothing about it is in your Needs you.

## 1.23.0

One database update (232): two new tables, and two tables rebuilt, keeping every row, to allow a new kind of attention row and a new message sender. Your Hive backs up its database by itself before applying it. Installing it keeps your workers running: the app restarts and drives the engine you have. It brings a new worker engine build, which applies by itself the next time every worker is resting. A worker or Queen session that was running before the update sees the new option on Swarm's tool once it restarts.

### New features
- Queen now hears when work has merged but its release is overdue. That is 30 minutes after the merge when other unfinished work waits on it, or once it has waited longer than 90% of recent releases in its repository (a day, until a repository has 20 measured). She gets one row per repository, naming who releases it, the merge commit and what waits on it. She decides whether you need to know.
- Whoever releases that work gets one reminder from Swarm. It says it authorises nothing: Queen's go is still what releases it. It is cancelled if the work leaves Awaiting release first.
- When Queen parks finished work for someone other than its assignee to release, she can name them. They can then tell her on that task what the release is waiting for.
- On the first check after installing, work that has already been parked for a while may raise a few rows and reminders at once: at most one of each per repository.

### Fixes
- Swarm's web build and test tools are updated to versions with no known security advisories. Nothing a Hive serves changes.

## 1.22.2

No database update. Installing it restarts the app and keeps your workers running. The merge check below lives in the worker engine, so it takes effect once the worker engine update is applied. A Hive applies that by itself when its workers rest, or you can apply it from Settings with Apply worker engine update, which restarts loaded workers.

### New features
- In a public repository your GitHub account owns, a worker no longer merges a pull request that another account opened unless you have said yes to that exact merge yourself. Queen's review is not enough for it, and neither is a command card Queen grants. The merge must name the pull request's current head, so your yes covers what you saw and nothing pushed after it. Private repositories, repositories other accounts own, and your own pull requests merge as before. (after the worker engine update)
- Queen's instructions now say that this merge is always yours, so she hands its card on to you instead of granting it.

### Fixes
- Swarm's own build passes its security audit again: it now uses url 2.5.9, which fixes RUSTSEC-2026-0592 (a stack overflow on nested `blob:` URLs).

## 1.22.1

No database update. Installing it keeps your workers running: the app restarts and drives the engine you have, and the worker engine is unchanged.

Whether to retry or reload 1.22.0 on any Hive before 1.22.1 is the operator's call. 1.22.1 carries everything 1.22.0 does.

### Fixes
- Installing an update no longer fails because your Claude workers are slow to restart. When a newer Claude release was on disk, the new app asked each worker to restart onto it before it started answering. An install could then give up after 30 seconds and roll back a working update. The app now answers first and asks the workers afterwards.
- An install now waits as long as the new app is still starting, up to four minutes, instead of 30 seconds. One whose app stops or restarts is still rolled back as quickly as before.
- A rolled-back install no longer throws away what your Hive wrote during it. When the release it goes back to can read the database as it stands, the database is kept. Otherwise it is restored from the copy taken before the update, as before, and the database it replaces is now kept in the backups folder (the newest three) instead of being lost.
- A rollback onto 1.22.0 or older, or onto a development build from before this release such as 45a9243a, always takes the second path: it restores the pre-update copy and keeps the replaced database. Those releases cannot say which database they read, so keeping the live database starts with rollbacks onto 1.22.1 or later.
- Keeping the live database has run only in the installer's test script, against a stand-in for Swarm's own command. It has not yet run on a real database or in a real rollback.
- `swarm-package rollback` again refuses to go back to a release that cannot read your database. Since September that check had silently stopped working.

## 1.22.0

One database update (231): a new table and one new column. Your Hive backs up its database by itself before applying it. Installing it keeps your workers running: the app restarts and drives the engine you have, and the worker engine is unchanged. A worker or Queen session that was running before the update sees Swarm's new tool once it restarts.

### New features
- When a worker answers someone who raised a Jira ticket, its reply now waits in Needs you as a draft, naming who raised the ticket. You can edit it, and one press posts it to the ticket straight away. The card then shows whether Jira took it, or why not. Only replies a worker drafts wait for your press: a worker can still post a comment on a ticket directly, as before.
- A ticket does not resolve in Jira while its drafted reply is waiting for you. It resolves once the reply is posted, or once you choose not to post it.

### Fixes
- A comment a worker posts on a Jira ticket now goes at once, instead of waiting up to a minute for the next Jira pass.

## 1.21.0

Two database updates (229 and 230). 229 rebuilds one table to allow a new kind of notification, keeping every row. 230 adds a column and two new tables. Your Hive backs up its database by itself before applying them. Installing it keeps your workers running: the app restarts and drives the engine you have, and the worker engine is unchanged. A worker or Queen session that was running before the update sees Swarm's new tool once it restarts.

### New features
- A GitHub review someone asks of you now waits in Needs you until you submit it, with the notes the worker wrote after reading the pull request. It clears by itself once GitHub stops asking: you reviewed it, the request was withdrawn, or the pull request was merged or closed.
- You can approve and merge from that card with one press. The worker suggests approving or requesting changes, and writes a comment to the author that you can edit first. Approve and merge posts the review under this machine's GitHub login, on the commit the worker read. It then merges only if the pull request is not a draft, nothing was pushed after the worker read it, its checks passed, and GitHub allows it. Otherwise it approves and tells you why it did not merge. Request changes needs a comment and never merges.

### Fixes
- A GitHub review asked of you no longer shows as done as soon as the worker writes its notes, so it no longer drops off the board while you still owe it.

## 1.20.0

One database update (228), adding a new table only. Your Hive backs up its database by itself before applying it. Installing it keeps your workers running: the app restarts and drives the engine you have, and the worker engine is unchanged. A worker or Queen session that was running before the update may only see Swarm's new tool once it restarts.

### New features
- You can add screenshots when you answer a request in Needs you. Paste one into "Tell the worker what to do instead", "Add an optional note" or "Ask a question", or use "Attach screenshot". Up to 4 go with one answer. The worker the answer goes to is told to open them, and only that worker, a worker holding the task, and Queen can see them. They stay on your Hive, kept while the request is open and for at least 90 days after.

### Fixes
- Messages from workers to Queen no longer stall when a long batch sits unsent in Queen's prompt. Swarm now finds its own unconfirmed message and sends it, or sends it once more labelled as a possible repeat. The oldest item waiting for Queen goes first, and a message held at a prompt shows under Queues.
- quinn-udp is updated to 0.5.16 for a published security advisory (RUSTSEC-2026-0538).

## 1.19.0

Three database updates (225, 226 and 227), each adding new tables only. Your Hive backs up its database by itself before applying them. Installing it keeps your workers running: the app restarts and drives the engine you have. It brings a new worker engine build, which applies by itself the next time every worker is resting, on an engine from 1.18.0 or later. On a Hive still running the engine from 1.17.10 or earlier, update it once yourself from the Worker engine card in Settings. A worker or Queen session that was running before the update sees Swarm's new tools once it restarts.

### New features
- GitHub review requests addressed to you, and issues assigned to you, now arrive on the board as drafts for Queen to route. Swarm reads them through this machine's gh login, on every repository that login can reach, when it starts and every five minutes after. There is no switch to turn this off yet.
- A worker can have its change read by a second agent that sees only the task and the diff, and the verdict shows on the task's card in Review. It is shown, never required: work without one reads "Not checked" and is not held for it.
- A task can name paths its work must not touch, such as `crates/swarm-terminal/**`. Whoever files the task, or Queen, sets them; a worker can ask for a change but cannot loosen them. At Review, Swarm compares them with the task's commits and shows Queen any crossing on the card, and that work waits for her instead of closing by itself.

### Fixes
- A commit recorded by a short SHA or a branch name is now kept by its full SHA, so recording the same commit again no longer lists it twice.
- Work that renamed a code file into a documentation folder could settle as documentation only. Each commit's changed paths are now recorded with a rename as both its old and new name.

## 1.18.5

No database update. Installing it keeps your workers running: the app restarts and drives the engine you have. It brings a new worker engine build, which applies by itself the next time every worker is resting, on an engine from 1.18.0 or later. On a Hive still running the engine from 1.17.10 or earlier, update it once yourself from the Worker engine card in Settings.

### New features
- A release that has to swap the worker engine now installs itself the next time every worker is resting, instead of waiting for you to press Install. Each worker restarts once and comes back on its own conversation, and the Updates card says so before it happens. It needs automatic install and the worker engine's automatic update both on, which they are by default; turn either off to keep pressing Install yourself. A swap that stops workers and does not finish is not tried again by itself, and the card says so. This starts with the next such release, once this one is installed. An engine from 1.17.10 or earlier still waits for you.
- The Apiary roster now says why a member Hive is behind on releases, and who can move it: for example, its workers are busy, the release would end worker sessions, the download is failing, or automatic install is off. Before, all of these read the same. A member reports this once it runs this release.

### Fixes
- A long message to Queen or a worker could arrive with only its last few hundred characters. It then showed as uncertain, and held later messages behind it as if someone were typing. A long message to a Claude session now arrives as one paste. Messages already marked uncertain are not resent by themselves.
- Each release is now offered to every worker engine it can drive without anyone listing those engines by hand when it is published, so a Hive on an older engine is no longer held back by a slip at publishing.
- A Hive on 1.18.0 to 1.18.3 whose worker engine is already up to date holds this release until you press Install on the Updates card, as with 1.18.4. Installing it keeps your workers running. Releases after it install themselves.

## 1.18.4

No database update. This release changes the worker engine, but installing it keeps your workers running: the app installs first and drives the engine you have. On an engine from 1.18.0 or later, the new engine applies by itself the next time every worker is resting. On a Hive still running the engine from 1.17.10 or earlier, update it once yourself from the Worker engine card in Settings ("Prepare worker engine update", then "Stop workers and update"); that restarts its workers, and after it, updates install by themselves.

### New features
- A new release now installs itself once every worker is idle, not only while you are away. While you are at the Hive, a worker in the middle of a turn still holds it. The app restarts and your workers keep running.

### Fixes
- Hives on 1.17.10 never installed a 1.18 release by themselves, because each one looked like a change that would stop every worker. It never was: the app installs alone and the workers keep running. These Hives now install this release by themselves while their operator is away.
- A Hive on 1.18.0 to 1.18.3 whose worker engine is already up to date holds this one release until you press Install on the Updates card. The card may warn that installing ends every worker session; for this release it does not. Releases after this one install themselves.
- The Apiary roster no longer says a member's engine update "swaps by itself" when that member cannot apply it alone. It names the Worker engine card instead.
- Security: the library that carries every worker's Swarm calls (rmcp) moves from 3.1.2 to 3.9.0, for three published advisories. It passes Swarm's own tests, but a live worker session on it has not been watched yet.
- Security: the database library (rusqlite) moves to 0.41, and its bundled SQLite from 3.50.2 to 3.54.1, for a published SQLite advisory. Your database file is unchanged.

## 1.18.3

One database update (224). Your Hive backs up its database by itself before applying it. This release changes the worker engine, but installing it keeps your workers running: the app installs first and drives the engine you have, and the new engine applies by itself the next time every worker is resting. Changes to Queen's and the workers' instructions reach each of them when it next starts.

### Fixes
- Work a worker blocks "Waiting on: Queen" is now in Queen's queue and wakes her. Before, it sat in nobody's queue until its recheck sent it back to the worker unchanged, and nothing asked you either.
- When Queen answers the worker on that task, the task comes back to the worker by itself. If she does not answer, it reaches your blocked escalations like any other unattended block.
- Tasks already parked waiting on Queen move into her queue when this release installs. Their notes stay as written, and each gets one history line saying why it moved. Any blocked for more than twelve hours show in your blocked escalations straight away.
- A worker can no longer park work as waiting on another worker on the board, or on an outside party for something only you can do. It is told the form that works: a link to the task it waits on, or a wait that reaches you or Queen.

### New features
- Queen can now grant two kinds of command card she used to hand to you: a guarded production write of display content (translation or UI strings, or navigation entries), and a read-only staging check through an application's sanctioned test session. She grants one only after finding its guards in the script herself.

## 1.18.2

No database updates and no worker engine change. Installing it restarts only the app, and your workers keep running.

### Fixes
- An update that installs itself while you are away no longer fails when a worker engine update is also waiting. With 1.18.1, the new app could start the engine update before it answered the install's health check. The install then gave up and rolled back, and workers could not start until the machine restarted.
- The worker engine update now waits while an install or another update step is running, and its card says so.
- If a failed install left workers unable to start ("terminal host is draining for an update"), Swarm now clears that by itself once nothing is still using it, and your workers start again.

## 1.18.1

No database updates. This release changes the worker engine, but installing it keeps your workers running: the app installs first and drives the engine you have. The new engine then applies by itself the next time every worker is resting, which restarts your workers once with their conversations kept. That first update goes through the engine you have now, which names one waiting worker per check, so it can take a few checks longer than later ones.

### Fixes
- A waiting worker engine update now applies within about a minute of every worker resting, instead of waiting for hours or for you to press the button. Swarm stops the workers it can see are resting, the engine stops the rest in the same check, and nobody is restarted just to be checked.
- When something real holds the update, nobody is stopped. The engine card lists only what holds it and why: a question waiting for you, you using a worker's terminal, text typed at a prompt, or a worker still working.
- Scrolling, Esc, arrow keys and the terminal's own replies no longer hold the engine update as unsent input. Only text actually typed at a prompt holds it.
- If the update cannot apply after Swarm stopped a worker for it, that worker comes back at once on its own conversation.
- A worker Swarm stopped for the update is told, once it rests again, that any scheduled jobs it had are gone.
- The engine names every worker holding an update in one check, not one at a time. (after the worker engine update)

## 1.18.0

Three database updates (221, 222 and 223). Your Hive backs up its database by itself before applying them. This release changes the worker engine, but installing it keeps your workers running: only the app installs, because it still drives the engine you have. The new engine arrives when you apply the worker engine update from its card, which stops and restarts your workers once. After that, engine updates apply by themselves while every worker is resting. Changes to Queen's and the workers' instructions reach each of them when it next starts.

### New features
- A new setting, Queen grants command cards, lets Queen allow a worker's "allow this command" card for work she reviewed, so it never reaches you. The worker must say whether the command touches a credential, a permission, spending over $25 or something deleted for good; those still come to you, and so does any card Queen hands on, with her reason. While it is on, Queen's cards are listed on the Queues page under Command cards with Queen rather than in your inbox. It starts off.
- A waiting worker engine update now applies by itself the moment every worker is resting, and the engine card says what it is waiting for and who was stopped and came back. A checkbox on the card, "Update by itself when every worker is resting", turns it off; it starts on. (after the worker engine update)
- A release that changes the worker engine no longer ends every worker session when it installs. The app installs first and your workers keep running; the engine follows when you apply the worker engine update.
- Queen starts a new Claude conversation once a week, forked from her last, at a start that is already happening. She keeps what any restart gives her. Her old conversation file stops growing, and Claude Code removes it after 30 days. (after the worker engine update)
- Workers can now see the images attached to their Jira issue, including screenshots pasted into comments, instead of asking you what they show.
- With Workers read production for their task turned on, a read-only SQL query sent to an admin SQL endpoint in read-only mode counts as a read, so it no longer needs a card.
- When Queen tells a worker to close or reopen a pull request, or to re-run its checks, the worker now does it without asking you.

### Fixes
- A command card whose task or asking session has ended no longer waits in your inbox for an Allow that could not grant anything.
- A go from Queen about work a worker had handed off no longer waits hours behind that worker's other task.
- A draft waiting on unfinished work can now be moved to Blocked, and the board shows it as waiting rather than as a plain draft nobody has read.
- Swarm no longer closes finished Review work while a message to its worker is still on the way, which had cancelled that message unread.
- A task move no longer fails with "database is locked" when another write is in progress; it waits its turn.
- Your answer "I will say when" no longer leaves Review work sitting unseen for hours. It holds Draft and Blocked work only.
- A worker engine update that changed the protocol is no longer recorded as timed out when it succeeded.
- The Updates card no longer promises "Workers stay online" for a release that would stop them.
- Swarm now stops within a bounded time when asked to, instead of being killed by the system after 90 seconds.
- The engine timer no longer tells you to apply an engine update from the card when it would apply by itself, and Swarm's journal now says why an automatic engine update is waiting.
- On a Hive that reloads from a development checkout: the build output folder stays under 20 GiB, and a reload that compiled but could not write its bundle (a full disk, say) says so instead of "did not compile".

## 1.17.10

One database update (220). Your Hive backs up its database by itself before applying it, and your workers keep running. The new setting below takes effect only after the worker engine update, which does stop running workers. The worker engine card says when one is waiting.

### New features
- A new setting, Workers read production for their task, lets a worker read production for its own task without an "allow this command" card each time. A read is a web or API GET, a read-only query, a log or metrics query, or a cloud listing. It starts off, and only you can turn it on. Anything that writes, deploys, migrates, changes a setting or permission, spends money or reads personal data such as names or email addresses still comes to you as a command request, one command at a time. "Settings need a restart" lists the workers still running without it. (after the worker engine update)

### Fixes
- Reading the whole board no longer fails on a busy Hive. At about 60 open tasks a whole-board read had grown past what Claude accepts from one tool answer, so it came back cut to a short preview or was refused outright. The board now comes a page at a time, each page small enough to read whole. The first page names the 20 most recently closed tasks (it was 50). A worker's own list is paged the same way.
- With Queen releases reviewed work turned on, a production slot swap now comes to you as a command request. Before, a release Queen instructed could include one when a deploy workflow's production step was a swap. Queen and each worker pick this up when they next start.

## 1.17.9

Two database updates (218 and 219). Your Hive backs up its database by itself before applying them, and your workers keep running. One change below reaches Queen and the workers only when each next starts.

### New features
- With Queen releases reviewed work turned on, Queen now tells a worker to run a production deploy of reviewed work through that repository's own release script or deploy workflow, rather than to ask you for the command. Those deploys had been reaching you as "allow this command" cards. A database migration, or a change to production data, credentials, permissions, app settings or secrets, still comes to you as a command request, one step at a time. Queen and each worker pick this up when they next start.

### Fixes
- Swarm no longer holds a whole processor core for seconds at a time on a Hive with about two thousand tasks. Opening the decision inbox or the fleet checks cost about a second each. Each agent tool call ran a full coordination pass. Each look at the workers re-read every terminal's whole screen and scrollback. Pages and workers that waited behind all of that now get their answers sooner.
- An open control-room page now reloads only the parts an event can change. A worker starting or finishing a turn no longer reloads everything. In one before-and-after reading on a busy Hive, the API's background CPU fell from 52 to 30 ms a second and the worker engine's from 61 to 29.
- Queen moves Review and Draft work on her own instead of waiting to be told:
  - Approved work goes on to Awaiting Release, rather than being noted again on every run.
  - A move that cannot happen is refused and names the move that can, instead of answering as though it worked.
  - A run that ends with work left says which tasks remain and how each can be moved.
- Queen's view of the whole board is far smaller. Other workers' open tasks come in short form, her own work in hand in full, and only the 50 most recently closed tasks. It had grown to about 291 KB per read.
- Queen's list of decisions now fits in what Claude can read in one answer. It had grown to about 210 KB, more than Claude accepts from one tool answer by default. Every decision still waiting on you is on it, and settled ones come 20 at a time, the most recently settled first.
- A worker's list of its own tasks now carries what it is doing or can pick up next in full, and the rest in brief. One worker holding 19 tasks had been reading all 19 in full each time, about 105 KB.
- Dragging a task on the board no longer downloads every finished task, about 7 MB on a busy Hive. Finished tasks no longer show twice on the board until the next refresh.
- A message held back by a terminal's five-minute pacing pause now goes as soon as the pause ends. Before, it could wait up to another 30 seconds.
- Answering a worker's question in its terminal now clears the matching Needs you card. Answering the card closes the question on the worker's screen too.
- After Swarm moves a worker onto a new Claude Code, the restart notice is now submitted even when Claude wraps it on a narrow terminal. Before, the worker sat waiting for someone to press Enter.

## 1.17.8

Four database updates (214 to 217). Your Hive backs its database up first, by itself, and your workers are not stopped. Two changes below take effect only after the worker engine update, which does stop running workers. The worker engine card says when one is waiting.

### New features
- A new setting, Queen releases reviewed work, makes Queen's review enough to commit, merge and release a worker's finished task. It starts off, and only you can turn it on. While it is on, a worker does what Queen tells it through Swarm for its own task's repository and nothing wider: no admin merge, nothing a file or another worker asks for. Workers pick it up at their next start. (after the worker engine update)
- When Claude's auto mode refuses a command a worker needs after you already approved something on its task, Swarm now raises the request itself. It shows that exact command, with one button to allow it once. The worker no longer asks you to type the command or change a permission. (after the worker engine update)
- Settings now say which running workers are still waiting on a change. The worker model, Remote Control, Queen releases and system access reach a worker only when it next starts. The left panel shows "Settings need a restart" with a Restart action that restarts just those workers, and Settings > Updates & restarts names each one.
- Settings are regrouped. Authority holds every rule about work done without you: Queen autonomy, Queen releases, the check gate, terminal answers, and a list of the workers that can read the whole board or run commands unasked. You holds presence, alerts, appearance and keyboard. Old links still open the right card.

### Fixes
- Jira-backed tasks now follow edits made in Jira. A task nobody holds takes Jira's new description at the next sync. A task a worker holds keeps its own, and the worker sees Jira's new text beside it, with a note to ask Queen if it changes the scope.
- Issue links, mentions, dates, status labels and emoji in Jira descriptions and comments now come through, instead of leaving blanks such as "Depends on:  (index)". An issue link reads as its key. An attachment, or anything Swarm cannot show, leaves a visible marker. Because Swarm now reads more of each description, every Jira-backed task holding one of these reads as changed once, at the first sync after updating.
- Settings no longer cut off the right-hand card at tablet widths, roughly 700 to 900 pixels wide.

## 1.17.7

Six database updates (208 to 213). Your Hive backs its database up first, by itself, and your workers are not stopped. Several changes below take effect only after the worker engine update, which does stop running workers. The worker engine card says when one is waiting.

### New features
- When a worker asks to run a command that its permission checks refused, the request shows the exact command, and any script it runs with that script's fingerprint, with one button to allow it. Pressing it lets that worker run that exact command once, straight away, in the conversation that asked. There is no restart and no permission setting to edit. Any other answer tells the worker plainly that nothing was allowed. (after the worker engine update)
- Email reply cards have two new ways out of Needs you. Don't send closes the reply with nothing sent. Save as draft in Outlook puts the reply in your Outlook Drafts. Saving a draft needs permission to write to that mailbox; if Microsoft refuses it, the card offers "Reconnect for drafts", a sign-in that asks for it.
- Tools connected from outside, such as Claude through the Swarm connector, can file work without naming a repository and suggest which worker should take it. They can also list the workers, read back what they filed, and search open tasks for duplicates. A misspelled worker name gets the closest names suggested. Queen still assigns everything they file.
- Swarm moves a resting Claude worker onto a newly installed Claude release in place, where Claude allows it, instead of stopping and starting it. A new setting, Settings > Workers > Remote Control, lets each Claude worker also appear in the Claude app and at claude.ai/code. It starts off. While it is on, Swarm cannot move a connected worker this way. (after the worker engine update)
- Claude now tells Swarm when a worker's turn starts and ends, as well as Swarm reading the screen. A worker mid-turn reads as working even when its screen looks idle. A turn stopped by an API error shows Blocked with the reason. If Claude drops a worker's Swarm tools, Swarm reconnects them. (after the worker engine update)

### Fixes
- Answering a worker's question in its terminal now closes the matching Needs you card whichever way Claude words the answer, and keeps any note you typed beside your choice. (after the worker engine update)
- "Ask Claude to change it" on an email with no reply yet now writes the first reply instead of failing.
- An email reply whose delivery Microsoft never confirmed now shows its text and offers Retry the send. Rewriting a reply that had already reached some people no longer sends them a second copy.
- A worker start held back because the machine is busy now says whether CPU or memory was the reason, instead of always blaming memory.
- Queen's task listing fits in one reply again. On a long-lived board it had grown big enough to disconnect her Swarm tools.
- Connecting Claude to your Hive's public address while you are signed in now reaches the approval page instead of being refused.
- A worker is no longer flagged for "Newer conversation history" because of other Claude conversations in its folder.
- An auto-mode refusal on the roster clears once the worker carries on and runs something else. (after the worker engine update)
- Swarm no longer types /restart into workers whose Claude does not have it. (after the worker engine update)
- A worker resting with nothing running no longer reads "Buzzing · N monitors".
- A refused tool call no longer tells the worker that the database is damaged.
- A worker engine update held back by running workers now says so and points at the worker engine card, instead of counting workers mid-turn.
- Scout can now answer a second opinion Queen asked it on work it does not own.
- Searching Settings for "resolve" or "approve" finds the Jira setting "Ask me before resolving tickets".
- Push notifications are now signed without a cryptography library that had a security advisory. Your Hive's push key and the browsers subscribed to it carry over unchanged.

## 1.17.6

One database update (207). Your Hive backs its database up first, by itself, and your workers are not stopped.

### New features
- Jira projects have a new setting, "Ask me before resolving tickets", in Settings > Integrations > Jira. With it on, a ticket whose work finished without you closing it waits in Needs you until you choose Resolve in Jira or Leave open. The card says whether anyone has replied on the ticket. The setting starts off, so nothing changes until you turn it on. Completing a task yourself still resolves its ticket straight away.

### Fixes
- A worker whose turn ended with a shell or monitor still running now reads Buzzing, with "2 shells running" under its name, instead of Resting. The worker engine update warning counts that worker as busy, because the update would stop its shell.
- Updated a cryptography library (ctutils) to fix a security advisory published on October 23.

## 1.17.5

Three database updates (204, 205 and 206). Your Hive backs its database up first, by itself, and your workers are not stopped.

### New features
- A blocked task now says what it is waiting for and who has to act: another task, a decision, something you must do, someone outside the Hive (with a time to check back), or a date. It goes back to its worker by itself when the wait clears: the other task finishes, you answer, you press Done, the check-back time comes, or the date arrives.
- A worker whose task is waiting on someone else is no longer stuck on it. The waiting task moves to Blocked, so the worker gets on with its other tasks and their messages meanwhile. When a worker asks you a question about its own task, the task waits on your answer and comes back to the worker when you give it.
- In an Apiary, a blocked shared task tells every Hive what it waits for, who must act and when it comes back. The Keeper's list of Hives says which members run a release too old to send this.

### Fixes
- Needs you no longer lists a question as a to-do you can only mark Done. A worker that asks you to approve, choose or decide is told to ask it as a decision, which gives you answer buttons. A task already waiting on your answer waits on that decision instead of showing up a second time as a to-do.
- Needs you says what each item needs from you, and that the tasks are paused, not their workers. An item from a decision you said you would carry out yourself now names the decision, not only your answer.
- On the Keeper, "Hives are behind" asks about each Hive once per release, and only about Hives that are in touch. It offers "Tell its operator" or "Leave it for now", because the Keeper cannot install on a member.
- Queen no longer wakes herself every few minutes over her own notes, or over blocked work that cannot move yet.
- A message to a removed worker, or about a task that has closed, is cancelled with the reason recorded. Until now it sat in Queues indefinitely, or arrived late as if it were current.
- A Hive that reloads from a source checkout keeps only its newest three pre-migration database copies. Until now it kept every one, 2.5 GB on the Keeper.
- Updated the libraries Swarm uses to check certificates on secure connections, to fix three security advisories published on October 19 and 20.

## 1.17.4

One database update (203). Your Hive backs its database up first, by itself, and your workers are not stopped.

### New features
- Terminal history, in Settings > Maintenance: choose how long your workers' terminal history is kept, from 1 to 30 days. Seven stays the default, and the 512 MB limit still applies. Shortening it removes older history straight away. A Keeper can set it for every Hive. (after the worker engine update)

### Fixes
- When Queen messages a worker that is busy on a different task, Swarm now says why the message is waiting. A worker only gets messages about its other tasks between tasks. Until now these messages waited silently and looked like failed deliveries. Queen is told which task the message is waiting behind, and Queues shows it as "Waiting for its Active task to finish".
- A Hive whose Apiary membership has run out no longer retries its Keeper every second. It now waits longer after each refusal, up to two minutes. Until now, it logged a "401 Unauthorized" line every second until its membership renewed.
- On the Keeper, the list of Hives uses the full width of the page instead of half of it.

## 1.17.3

Three database updates (200, 201 and 202). Your Hive backs its database up first, by itself, and your workers are not stopped.

### New features
- A Hive's Apiary membership now renews itself. Until now, membership ran out thirty days after a Hive joined and nothing renewed it, so every member quietly dropped out of its Apiary a month in. Each Hive now renews during its normal sync, from fifteen days before it would run out. A Hive whose membership has already run out reconnects by itself once it installs this release, for up to sixty days after it ran out, unless its Keeper removed it.
- The Keeper's list of Hives says when a Hive's membership has run out, or is about to, instead of "This Hive hasn't reported to the Keeper yet".
- Check gate, in Settings > Workers: a Hive can hold work open until its GitHub CI passes. It reads CI through the machine's own gh login. It starts off, so nothing changes until you choose a level. A Keeper can set it for every Hive.
- Worker model, in Settings > Workers: one Claude model (Opus, Sonnet or Haiku) for all of a Hive's repository workers, or Claude's own default. Queen keeps Sonnet. Each worker switches when it next starts; nothing is restarted for it. A Keeper can set it for every Hive, and its list of Hives shows workers that haven't switched yet.

### Fixes
- On the Keeper's list of Hives, each Hive's Logs, Watch, Take over and Remove buttons stay together. Remove no longer drops onto a line by itself, and Take over is the same size as the others.
- Updated rustls, the library Swarm uses for secure connections, to fix four security advisories published on October 14.

## 1.17.2

No schema migration, and your workers are not stopped.

### New features
- A Keeper can set Night Watch hours for every Hive, in "What every Hive must run". Each Hive runs them in its own time zone, so 10 PM to 7 AM means ten at night wherever that Hive is. On a member, the switch and the hours show as locked, with "Set by your Apiary", and its time zone stays its own to change. A Hive that has never chosen a time zone is asked for one, with the hours already filled in. Until then, the Keeper's list of Hives says its operator hasn't chosen one yet, not that it needs updating. When the Keeper stops setting the hours, each Hive gets its own back.

## 1.17.1

No schema migration, and your workers are not stopped.

### New features
- A Keeper can set its Queen's autonomy for every Hive, in "What every Hive must run". Each presence is set on its own: At the Hive, Reachable and Night Watch. A level the Keeper sets is the one that Hive's Queen actually works to, and it shows in that Hive's Settings as locked, with "Set by your Apiary. Only its Keeper can change this." A level the Keeper leaves alone stays the Hive's own choice. When the Keeper stops setting it, each Hive gets its own level back. A Hive on an older release keeps its own levels, and the Keeper's list of Hives says its release can't apply them.

### Fixes
- Leaving an Apiary now frees a Hive from everything that Apiary required. Since 1.16.9, a Hive that left still had "Ordinary releases install automatically" locked, by an Apiary it no longer belonged to.

## 1.17.0

⚠️ This release carries two schema migrations, 198 and 199. Both add tables and
change none. **The pre-update backup is automatic — there is nothing for you to
do.** Your workers are not stopped, because the terminal protocol has not changed.

### New features
- A Keeper can set a minimum Swarm release for shared work, in "What every Hive must run". A Hive below it keeps its own work, but its claims on Apiary tasks, promoted Jira issues and handoffs are turned down, with the release it runs and the one it needs. The Keeper's list of Hives names the release holding a Hive back, and that Hive's Apiary page says why it can't take shared work. Only the Keeper needs this release for the minimum to apply.
- The Keeper's list of Hives shows what is wrong with each Hive, worst first, with what to do about it. It covers a sync stuck at a step, a worker engine update that's waiting or failed, low disk, memory running short, and stuck workers. A healthy Hive shows nothing extra.
- Opening a Hive's log on the Keeper shows its last day of contact, in five-minute slots, with the gaps named.
- The Keeper is notified through Needs you about three faults, once each time they happen: a sync failing for ten minutes, a worker engine update that failed, and disk under 512 MiB. Each clears by itself when the fault ends. Low disk stays raised until the Hive is back above 2 GiB, so a reading hovering at the line doesn't notify again and again.
- A Usage panel on the Keeper shows what each Hive spent over 7 or 30 days, its own included. It shows tokens, weighted as on the local Usage page, and busy time, which is the time its workers spent working, summed across workers. It also shows Apiary totals and a split by model, and each Hive opens to its workspaces. Busy time is approximate and counts from this release on.
- Health and usage come from members on this release. A Hive on an older release shows only its version and when it was last heard from until it updates.

### Fixes
- Pending updates no longer push the worker list out of the bottom left of the screen. Each one is now a single line with its action, which still asks before restarting anything. On a 1366×768 screen, both updates waiting used to hide the worker list completely.
- A Keeper saving its required settings no longer stalls its members. Since 1.16.9, a member could read the new settings as out of date and stop with "Stopped at project catalog" for about 15 seconds.
- A claim or move on Apiary work reaches the Keeper at once, instead of waiting up to a minute.
- The Keeper's Swarm versions list shows each Hive's name in full. The name was cut off ("Meado") and the status badge sat on top of the version.

## 1.16.9

### New features
- A Keeper can require settings of every Hive in its Apiary, from a new "What every Hive must run" panel on its Apiary page. The first is "Ordinary releases install automatically". A required setting is locked on every Hive: its Updates card shows "Set by your Apiary", and its operator can't turn it off, or turn off checking for releases, while the requirement stands. When the Keeper stops requiring it, each Hive's own choice comes back. A Hive that can't accept a requirement has to leave the Apiary, and its Apiary page says so.
- The Keeper's list of Hives says when a required setting isn't in effect on a Hive, and why: it hasn't checked in, hasn't picked up the policy yet, or its release is too old. A Hive that's in line says nothing extra.

### Fixes
- After a takeover, the Hive that was taken over can take its own Queen back with Resume Here as soon as the takeover ends. Its terminal used to sit on "Checking terminal control…" with a Resume Here that did nothing.
- Updated a networking library to fix five published security issues (quinn-proto 0.11.19).

## 1.16.8

### New features
- Handing back a takeover keeps you watching that Hive. The takeover window becomes a watch window, so you can see what happens next; Stop watching closes it.
- Watching or taking over a Hive the Keeper hasn't heard from in more than ten minutes says so straight away: when it was last heard from, and that it may be asleep or offline. Before, the window waited a minute and then failed.

### Fixes
- After a takeover is handed back, the Hive that was taken over gets its terminal back straight away. Its operator used to be unable to type or resume, even after refreshing, until the takeover's five-minute lease ran out. (after the worker engine update)
- The Hive that was taken over shows that control was given back within a second or two, instead of at its next check-in.

## 1.16.7

### New features
- The Keeper can read the log of every Hive in its Apiary. Each Hive on the Keeper's Apiary page has a Logs button showing that Hive's recent warnings, errors and Apiary connection events, newest first; the Keeper's own row shows its own log. Members send their log as they synchronise, even while they are retrying after a failure. Sharing is always on, and a member's Apiary page and Settings say so. Terminal output and anything typed are never shared.

### Fixes
- Typing in a takeover now reaches the other Hive. It was refused every time the other Hive's own browser had Queen open, which is almost always, while the takeover window still said you were typing. Install this on the Hive being taken over. (after the worker engine update)
- If a Hive does refuse your typing, the takeover window says so and why, instead of claiming you are typing.
- Watch and takeover windows show the other Hive's screen within a second or two of it accepting. Before, a window could sit blank for up to a minute.
- "Take back control" reaches the Keeper at once, so the Keeper's takeover window closes straight away.
- A member and its Keeper no longer contact each other dozens of times a second while connected.

## 1.16.6

### New features
- The Keeper's list of Hives shows when it last heard from each one, such as "heard from 3m ago", and highlights a Hive it has not heard from in ten minutes. A Hive that had stopped reaching the Keeper used to go on showing the release it last reported, so a Hive already updated could still read as behind.
- When a member Hive cannot synchronize, its Apiary page and Settings name the step that failed and when it will try again, for example "Stopped at project catalog · next try in 2m".

### Fixes
- One refused request no longer cuts a member Hive off from its Keeper. A single refusal used to stop it synchronizing for good: it stopped reporting its version and never accepted a watch or a takeover. It now keeps retrying, waiting up to five minutes between attempts, and recovers by itself when the refusal stops. Install this on both the Keeper and the member.
- A takeover no longer says "The takeover ended" a second after it opens. The window now waits until the other Hive has accepted.
- A watch window shows the other Hive's screen as soon as it opens. It used to stay blank until that screen next changed.

## 1.16.5

### Fixes
- The Updates card's buttons stay on the card. On a laptop-sized window the new automatic-install button ran off the edge, and on a phone the others already did. They now wrap within the card.
- Automatic install is a checkbox, "Install ordinary releases automatically while I'm away", instead of a button whose label described the opposite of its current setting.

## 1.16.4

### New features
- Swarm now installs ordinary releases by itself while you are away. A release that keeps your workers running installs on its own once you are away or in Night Watch, the same way the Install button would. A release that would stop your workers still waits for you. If an automatic install fails, it is not retried; the Updates card shows why and you install it from there. You can turn this off on the Updates card. From this release on, each Hive keeps itself current, so install this one by hand once.

### Fixes
- Needs you stops asking about the same Hive falling behind. Answering "Hives are behind the current release", even with "leave them behind", no longer brings the same question back at the next check. You are asked again only when there is a newer release or a different Hive falls behind.
- A Keeper built from a working copy no longer flags other Hives as behind on their database because of its own unreleased changes.
- Terminals no longer drop into a connect-and-disconnect loop after an Apiary member has been connected for a while. Each time a member reconnected, the Keeper held one of the connections your terminals share, until none were left.
- A Hive that never chose whether to check for updates now shows what its checks found. It was checking and then keeping nothing.

## 1.16.3

### Fixes
- Taking over a Hive works again after a takeover window was closed before that Hive accepted. Closing it early was recorded in a form the other Hive refuses, and it then ignored every later takeover. Only the Keeper needs this release; the repair to already-affected records runs on its own during the update.
- On a phone, an unconfirmed briefing no longer squeezes the worker switcher down to a sliver and pushes the header buttons off the screen. It shows as a small "!" beside the worker's name instead.

## 1.16.2

### Fixes
- Taking over another Hive now actually shows its screen and types into it. The Hive being taken over never sent its screen or accepted the keystrokes, so the takeover window stayed blank. Both Hives need this release for takeover to work between them.
- "Take back control" on the Hive being held returns the terminal at once, rather than when the Keeper next hears about it.
- Watching or taking over shows the other Hive's screen in this app's own terminal font at a normal size, instead of stretching it up to two and a half times.

## 1.16.1

### Fixes
- Watching another Hive no longer cuts off after five minutes. Nothing kept a watch alive while its window was open, so every watch ended five minutes in, mid-look. The window now keeps it open for as long as you are watching, including a Steward's, and it still closes by itself about five minutes after the window is closed or left behind.
- The Hive being watched is told how long the watch lasts if the watcher walks away, and the watcher's window says the same.

## 1.16.0

### Fixes
- Queen's reviews stop stalling on "Swarm could not confirm the last review reached Queen". When your answer to a decision parked a task for you to handle yourself, that park was recorded in a form Queen's review could not read, so any review touching the task failed before it was ever sent — and stopped until you pressed Resume. Parks are now recorded in the form the review reads, and existing ones are repaired on upgrade.
- A Steward's takeover no longer ends five minutes in while they are typing. 1.15.1 fixed this for the Keeper only.
- The Keeper holding a takeover can see how long it has left, as the Hive being held already could.

## 1.15.3

### Fixes
- Switching between workers is quick again. Returning to a worker that had been busy while you were elsewhere could take several seconds to reconnect, and occasionally much longer. Each time Swarm restarted, workers in the background were left waiting longer before their next reconnect, and switching to one paid that wait. They now reconnect promptly, and switching to one that is waiting reconnects straight away.

## 1.15.2

### Fixes
- Workers in auto mode really do stop showing as Resting while they work. 1.15.1 taught Swarm to read the provider's working indicator, but that indicator is not always on screen — on a phone-width terminal a leftover menu or a queued message can push it out of view. Swarm now also reads the footer's interrupt hint however short the terminal cuts it, which on a narrow screen is often just "esc …". Checked on live screens in both directions: working workers read as working, finished ones as resting.

## 1.15.1

### Fixes
- Workers in auto mode no longer show as Resting while they work. With auto mode on, the provider's "esc to interrupt" hint is cut short by the terminal width, and it was the only sign of work Swarm looked for. Swarm now reads the provider's own working indicator, which the cut cannot reach.
- Queen's reviews no longer stall waiting for you to press Resume. Swarm confirms a review arrived by seeing Queen start working on it, and in auto mode she never looked busy — so each review was declared unconfirmed and automation stopped. Same cause as the Resting problem, and fixed with it.
- A takeover that is being typed into no longer ends after five minutes. Nothing kept an active takeover alive, so every one expired mid-use.
- The Hive being taken over now shows how long the takeover has left.
- Pressing Install a second time while an install is already running no longer reports a failure for an install that succeeded. The second press is refused and the card shows the install already underway.

## 1.15.0

### New features
- A worker whose saved conversation has gone now tries the conversations it actually has, newest first, before starting over. Swarm used to ask the provider to "continue", which fails outright when the provider sees nothing to continue and tells Swarm nothing it can remember even when it works — so the same worker needed rescuing again next time. It now resumes a real conversation and keeps it. Starting fresh is still the last resort, unchanged. (after the worker engine update)

## 1.14.5

### Fixes
- Opening a window into another Hive no longer reads as though someone over there has to approve it. Nobody does — the Hive accepts on its own — but the old wording sent operators hunting for an approval button that does not exist.

## 1.14.4

### Fixes
- Watching or holding a Hive now uses the room the window has. The other Hive's terminal sat at its own fixed size in whatever space was available and never changed when the window did. It is scaled to fit rather than reflowed, so what you see is exactly what is on their screen.
- Taking over from a watch no longer drops back into a small panel. It gets the same full window watching does.

## 1.14.3

### Fixes
- A takeover can be ended. "Hand back" closed the window and left the Hive held: it kept telling its operator someone else was controlling it, and because a Hive can only be under one takeover at a time, every later attempt was refused. The only way out was taking control back at that keyboard and then stopping it.
- Stopping a takeover stays stopped. Taking back control wrote the decision down but never sent it, so the Hive that held the lease never learned, and the next sync re-established the takeover about half a minute later — with nothing the person at the keyboard could do about it.
- Watching a Hive now opens a full window with its own controls, including taking over from the moment you decide to. It was a narrow panel inside the Hive list with no control but closing it.

## 1.14.2

### Fixes
- Installing an update no longer fails because a background maintenance pass happened to be running. That check runs every two minutes and took the same lock, so an install that collided with it was refused outright — and because the request is consumed before the install starts, it never retried. An install now waits for maintenance to finish instead of failing against it.

## 1.14.1

### Fixes
- A join that failed once is no longer stuck forever. Any problem except an unreachable Keeper parked the request, nothing ever retried a parked one, and there was no way out but cancelling and starting over — so the screen kept showing the first failure's message for days, unchanged even after the cause was fixed. Parked requests now offer "Try again", which keeps the link and the terms you already accepted.
- A join that cannot finish now says which of five reasons it is, and what to do about each. "This Hive already belongs to an Apiary" and "the invitation does not match your link" need opposite actions and used to look identical.

## 1.14.0

### New features
- A Keeper can remove a Hive from the Apiary. Until now a Hive could only leave using its own credential, so one that had been reinstalled, decommissioned or lost — or whose credential had simply lapsed — stayed on the roster with nothing able to take it off. Removal is refused while that Hive still holds shared work, and says what to clear. The Hive keeps its own workers, tasks and repositories; only its place in the Apiary ends.

### Fixes
- Joining an Apiary now says why it was refused instead of showing an unclassifiable code. "The invitation expired; ask your Keeper for a new one" is something you can act on; `apiary_join_not_ready (409)` was not, and it stood for about twenty different causes.
- A worker that cannot be recovered now says which check stopped it, rather than one sentence that covered eight different situations and named none of them.

## 1.13.3

### Fixes
- A worker whose first start cannot find a conversation now starts a new session instead of going back to sleep. The repair shipped in 1.13.1 was real but unreachable: it sat behind a check that still required the provider's exact wording, so nothing an operator could see had changed. (after the worker engine update)

## 1.13.2

### Fixes
- A Hive that has fallen behind now stands out on the Apiary roster instead of reading exactly like one that is up to date, so the row that needs attention is the one that looks like it.

## 1.13.1

### Fixes
- A worker whose very first start failed could never be started again. Every attempt after it asked the provider to continue a conversation that was never created, and the way out only opened if the provider's refusal was worded exactly as expected. It now opens whenever that first start genuinely died — while still never replacing a session someone has typed into. (after the worker engine update)
- Taking over a Hive from the Apiary failed immediately, every time. The Hive being taken over had no way to receive the request or answer it, so the lease was never accepted and the window closed on a takeover that had not begun. It now completes between two machines.
- Watching a Hive no longer reports "no longer live" a second after it starts. The watch now waits for the watched Hive to answer, which it does on its own schedule rather than instantly.
- The Apiary roster is legible again: each Hive shows the version it is running and where it stands against the current release, the Watch button is no longer clipped to its border, and Take over no longer stretches across the row as though it were the ordinary thing to do.

## 1.13.0

### New features
- A Keeper can watch any Hive in the Apiary live, and a Steward can watch the Hives in their scope, at exactly the same depth. The window shows what is on screen now and records none of it.
- A Hive being watched always says so, on every screen, naming who is watching. It says so from the moment a watch is requested, before anyone can see anything, and it can be ended from the watched machine.
- A Keeper or a Steward can now take over a Hive's Queen: a reasoned, five-minute, exclusive lease over its terminal. The Hive being held shows that too, and the person at that keyboard can take it back at any moment with a reason of their own. Every takeover and every reclaim is recorded.
- Work filed against a repository another Hive owns now reaches that Hive, instead of sitting as a draft where nobody who could do it would ever see it.
- The Apiary shows what version every Hive is running, and raises one that has fallen behind the current release rather than leaving the number in a column for somebody to notice.
- Shared work that a Hive claimed and never started returns to the board, so a Hive that sleeps mid-pickup no longer holds it forever.
- When shared work is finished, the evidence behind that conclusion travels with it, so another Hive depending on it can inspect what it was closed on rather than taking the word of the Hive that closed it.
- Cross-Hive work waiting on something nobody will ever do now stops waiting and is raised, instead of sitting blocked and invisible.

### Fixes
- The person at a machine can now always take back control of their own Queen. A takeover that was being actively renewed could refuse them, which meant the busier the remote operator was, the more reliably the owner was told no.
- A Hive that restarted while under takeover no longer sits paused on behalf of a takeover that is no longer happening.
- Automation no longer resumes the instant a takeover ends. The Hive puts its own terminal back in order first, so nothing types into a half-finished command.
- A development Hive whose checkout was rebased no longer reports its reload as blocked when the work is genuinely present.

## 1.12.0

⚠️ This release carries six schema migrations, 177 through 182. Two of them
rewrite a table rather than add one: 181 adds the durable worker recovery
circuit, and 182 rebuilds `coordinator_actions` so an alert can name a worker
without naming a task. **The pre-update backup is automatic — there is nothing
for you to do.** `swarm-package` takes it before anything migrates, preferring a
consistent snapshot from the running API over a file copy, and keeps it in
`backups/` so a rollback has something to return to.

(The 1.11.0 notes told you to copy `swarm.sqlite3` yourself. That was wrong — the
installer had been doing it all along, and the advice has been corrected.)

Your workers are not stopped: the terminal protocol has not changed.

### New features
- A **Parked** tab sits beside Needs You. Work you decided could wait, and work
  waiting on something outside this Hive, are listed separately with how long
  each has been waiting — so deferring something no longer means losing track of
  it. It exists because parked work stopped nagging in this same release, and
  quiet work needs somewhere to be found.
- A worker can be given permission to READ the whole board without being able to
  move anything on it, so asking "what is happening" no longer costs a Queen
  turn.
- A worker that cannot start now reaches the board instead of failing silently.
  Previously an alert had to name a task, and a worker that never started owns
  no task, so there was nothing to say.
- The provider usage figures refresh on their own rather than when somebody
  happens to open the panel. They had been up to 42 hours stale.

### Fixes
- Queen stops re-reading a park or an external wait that has not changed. One
  had been re-derived 90 times. Work stopped this way is still listed as
  repeating, and returns the moment the task actually moves.
- Finished work whose evidence cannot close it no longer goes silent. Recording
  partial delivery used to satisfy the alarm while failing the thing that closes
  a task, so two tasks sat 56 hours with nobody told.
- An approval no longer survives the words it approved. Withdrawing an approved
  claim and recording a corrected one used to inherit the old approval — and
  silently swallow the new one.
- The conversation a worker is on follows a `/clear`, and is kept across the
  other ways a new conversation can start.
- A conversation pinned more recently than everything else is no longer treated
  as superseded by older history.
- An evidence gap is asked about rather than re-derived indefinitely.

## 1.11.0

⚠️ This release carries two schema migrations, 175 and 176. The first adds four
tables for the usage measurement; the second REBUILDS `task_commits`, which is a
table rewrite rather than an addition. The automatic backup covers a reload from
a checkout and NOT a tarball install, so copy your `swarm.sqlite3` before
installing this one. Your workers are not stopped — the terminal protocol has
not changed.

### New features
- Settings now shows what each worker is spending with its provider: fresh
  input, cache reads, cache writes and output kept apart, weighted into one
  comparable figure, per workspace and per day, over 7, 14 or 30 days. It is a
  comparison between workers, not a bill. It says how old the reading is,
  because the first pass reads every transcript once and can take minutes.
- A workspace with two workers in it names both of them rather than crediting
  one. The provider files its transcripts by folder, so two workers in one
  repository genuinely cannot be told apart, and the panel says so instead of
  guessing.

### Fixes
- On a phone you can now SEE which worker is busy instead of reading the word.
  Each state has its own colour and motion on the dot, and the worker picker
  speaks the same language as the rail, so the two cannot disagree.
- The worker picker no longer truncates the name you are looking for. The name
  is kept whole and the repository beside it is shortened first.
- The worker roster in Settings spans the full width again instead of being
  squeezed into one column.
- Queen stops restating the whole board every time she polls. Her polls were the
  largest single item on this Hive's provider bill, and this is the half of that
  fix that is already in effect.
- Queen runs on a cheaper model by default, so a Hive that leaves her checking
  automatically does not spend Opus tokens on it. An explicit model you choose
  for her still wins. (after the worker engine update)
- A commit made in another repository is no longer reported as missing. Swarm
  says which workspace it found it in rather than leaving a real commit looking
  fabricated.
- A member Hive whose join stalls can now recover it. A join that was approved
  but never landed no longer blocks every later attempt, and a failure says what
  went wrong instead of sitting silent.

## 1.10.0

⚠️ This release adds two database tables. The automatic backup covers a reload
from a checkout and NOT a tarball install, so copy your `swarm.sqlite3` before
installing this one. Your workers are not stopped — the terminal protocol has
not changed.

### New features
- Queen can move a Hive's tasks up to the Apiary level, where every member Hive
  can see them, without losing the task. The original stays put and keeps its
  history, evidence and decision links; the shared copy points back to it.
- A prerequisite chain moves as a whole or not at all. If moving a set would
  leave one end of a chain behind, the move is refused rather than quietly
  dropping the ordering that says what has to happen first.
- Needs You items now say whether you can answer them in a worker's terminal or
  only in the control room, instead of leaving you to find out by trying.
- If you answer in a terminal and Swarm could not use the answer, it now tells
  you on the question itself rather than leaving the item lit with no reason.

### Fixes
- A broadcast reaches every worker at once instead of waiting for each to finish
  what it is doing. Sending one before this, nine workers had it in five seconds
  and three took up to three minutes — long enough for "pause what you are
  doing" to arrive after the moment had passed.
- A worker sitting on a question now shows as waiting for you rather than as
  busy. On a phone the screen is narrow enough to cut the end off the line Swarm
  was reading, so it could not tell a question from work in progress.
- The same narrow-screen problem in reverse: a worker that really was working
  could read as idle.
- Answering in a terminal now works on every Hive rather than only on the one it
  was proven on — the half that captures your answer was missing everywhere else
  (after the worker engine update).
- Inline images in an email now reach the attachment store, so a task that says
  "see the screenshot" has the screenshot.
- Swarm says when terminal history is dropped at its size limit instead of
  shedding it silently.
- On a phone: the arrow keys are always visible instead of hidden behind a tap,
  Send with an empty box sends Enter, and the navigation button is where you
  would expect and points the way it will move.

## 1.9.1

One install-breaking bug, reported within an hour of 1.9.0 going out, and one
thing the phone terminal owed you.

**Before upgrading: nothing.** No schema change — this release stays at 172.

**Workers are not stopped.** The worker-engine protocol is unchanged at 17.

### Fixes
- **Getting the sign-in token wrong during install no longer makes the install
  impossible to repeat.** The prompt asked for at least 12 characters while the
  installer refused anything under 32, and the rejected token had already been
  saved — so running the documented command again skipped the prompt, re-read
  the same token and failed the same way, with nothing on screen naming the file
  that held it. The length rule is now written once, the prompt states it, and a
  saved token that cannot be used gets you asked for a new one instead of a dead
  end. If you type your own it needs 16 characters, which is the same rule the
  Hive applies when you change it later in Settings; pressing Enter to have one
  generated is still the easier path and now says so first.
- **A token you changed in Settings can no longer break your next update.** The
  installer demanded more characters than the Hive itself does, and updates,
  protocol preparation and protocol migration all ran that check — so rotating
  to a short-but-legal token would have failed every later update. The installer
  and the Hive now agree in both directions. Nobody had hit this yet.
- **More of the terminal on a phone.** With the terminal tools open, the five
  action keys wrapped three rows deep beside the d-pad and took 142px; they now
  sit in a grid exactly as tall as the d-pad, which gives the terminal back
  41px. The top navigation is still to come.

## 1.9.0

The release where Swarm stops quietly doing things and starts saying what it
did. Three of the changes below are about work that was already happening
without anybody being told.

**Before upgrading: copy your database.** This release migrates schema 168 to
172 — four migrations. The installer takes a verified backup before migrating
and checks it can still be opened by the release it would roll back to, so an
ordinary install is protected. That guard does not cover a hand-installed
tarball: if you are installing one of those, copy
`~/.local/state/swarm/swarm.sqlite3` first.

**Workers are not stopped.** The worker-engine protocol is unchanged at 17, so
this installs as an ordinary update and running terminals keep their sessions.

### New features
- **Answering in a worker's own terminal now clears the matching question in
  What needs you.** You answer where the worker asked, and the alarm goes down.
  Swarm only does this when the engine confirms the answer was completed and
  exactly one open question matches it — and when it cannot, the item stays open
  and says which of those was the problem, rather than leaving you wondering
  whether it was seen at all.
- **You can turn that off, and only you can.** Settings → Your Hive → Terminal
  answers. It is on to begin with. Changing it needs your operator credential
  rather than just a request from this machine, because every worker runs on
  this machine too, and turning off the resolution of your own decisions is not
  something a worker should be able to do.
- **The App and API card now says what the last worker-engine update did** —
  which release it moved between, when, how many workers it stopped, and whether
  anybody asked for it. Most engine replacements are automatic; until now the
  only record of one was in the system journal.
- **Your Hive tells you when it replaced the engine on its own.** It compares
  the engine that is running against the one it saw last time rather than
  waiting to be told, so a swap made by the update timer, or by hand at a shell,
  is reported the same way. An attempt that started and never reported back —
  which is what a Swarm replacing itself mid-update looks like — says exactly
  that, and is never shown as a success.

### Fixes
- **Tickets waiting on a release now close themselves when it ships.** Work
  parked in Awaiting Release sat there after the release that carried it,
  sometimes for a day, because recording the deployment was a step someone had
  to remember. Swarm now checks whether a pushed tag carries every commit a
  parked ticket recorded, and closes the ones it does.
- **Swarm no longer says a conversation was "restored" when it was not
  checked.** If the conversation you chose was unavailable and the provider's
  own continuation picked one instead, the terminal now says so rather than
  reporting the same confident success it gives an exact match. The provider
  chose; nothing compared its answer to yours.
- **The Updates card stopped promising silence it was not keeping.** It said
  "until you choose, this Hive contacts nothing" while checking was already on.
  It now says what actually happens: about every four hours, on unless you turn
  it off, and turning it off means contacting nothing at all. A check still
  sends no version, no identity and no counts, and nothing installs without you.
- **A failed engine update now leaves a record instead of a silence.** If the
  swap could not be carried out after your workers were already stopped, that is
  written down with the reason — previously the short roster was the only sign.
- **The release build refuses to start without enough disk to finish**, naming
  what is safe to delete, rather than dying part way through and leaving a
  half-written build.
- **The README, the install guide and the day-to-day guide were rewritten and
  corrected.** Several of them described a product two weeks behind this one,
  including install commands for a version that no longer exists and a promise
  that you would be told before an engine update — which is not what happens.

## 1.8.1

Fixes for things that were reported, and one that had been quietly wrong since
before 1.8.0.

**Before upgrading: nothing.** The installer takes a verified database backup
before migrating and checks that backup can still be opened by the release it
would roll back to. This release migrates schema 167 to 168.

**Workers are not stopped.** The worker-engine protocol is unchanged at 17, so
this installs as an ordinary update and running terminals keep their sessions.

### Fixes
- **Working workers no longer show as Blocked.** The part of Swarm that
  *reports* on a worker was sandboxed away from your home directory while the
  part that actually *runs* it was not — so it looked at every workspace, found
  it unwritable from where it was standing, and marked healthy workers Blocked.
  Reported on a freshly built machine where all eight workers were answering
  broadcasts while the board called them Blocked.
- **An answer given in a worker's terminal can no longer resolve a different
  worker's question.** Two workers asked the same question is an ordinary
  thing; the check that was meant to keep their answers apart was missing.
- **Swarm checks for updates on its own now.** A new Hive never used to check
  at all unless someone went looking for the setting, and a Hive that did check
  only did so once a day. It now checks when it starts and every four hours.
- **"Retry conversation checks" says what happened.** It always worked — it
  just looked identical whether it found something or not. It now reports that
  it ran, or that it could not.
- **The conversation panel is readable.** Workers with nothing to check yet —
  the normal state of one that has never run — are counted rather than listed
  one by one, so a real problem is not pushed down the page. Two raw timestamps
  became the sentence they were for: "a newer transcript appeared 32 seconds
  after the saved conversation's last entry".
- **Diagnostics is sized like the secondary button it is**, instead of being
  the largest thing in a column of notices. It keeps its full touch target on
  touchscreens.
- Apiary membership survives leaving and rejoining: departure ends authority
  without discarding identity, history or receipts.

## 1.8.0

A more welcoming Apiary — join a team with less setup and see shared work more
clearly — plus a much shorter way to connect Outlook, and a shorter one for Jira
that asks for a credential you own.

**⚠️ Before upgrading: two integrations may need reconnecting once.** This is a
deliberate change and it is the only manual step.

- **Outlook.** If your Hive used its own Microsoft app registration — a tenant
  ID, client ID and client secret you typed in — reconnect in
  Settings → Integrations after updating. Setup is now a single
  **Sign in with Microsoft**, so there is nothing to type the second time.
- **Jira.** If your Hive connected through Atlassian OAuth, reconnect with your
  site address, account email and a personal API token. A Jira connection that
  already used an API token keeps working untouched.
- Jira stays optional for Apiary membership, and an integration that needs
  reconnecting does **not** mean leaving and rejoining an Apiary.

The installer takes a verified database backup before migrating and checks that
backup can still be opened by the release it would roll back to. This release
migrates schema 164 to 167.

**Workers are not stopped.** The worker-engine protocol is unchanged at 17, so
this installs as an ordinary update and running terminals keep their sessions.

### New features
- **Connect Outlook with one click.** Email setup no longer asks for a tenant
  ID, client ID or client secret. Swarm ships its own Microsoft registration and
  signs in as a public client, so there is no secret to store or rotate — and
  work, school and personal Microsoft accounts all sign in at the same button.
- **Connect Jira with a credential that is yours.** Jira now uses your own
  Atlassian API token: scoped to your account, revocable by you, and nothing
  shared between installs. The setup steps say which kind of token to create and
  why the other kind fails later rather than at connect time.
- **Jira tells you before its token lapses.** Atlassian expires API tokens
  within a year of creating them. Swarm now records when a connection was made
  and warns about a month ahead, instead of a working Jira turning into an
  unexplained refusal one morning.
- **Join an Apiary once.** Paste an invitation, review it and submit; after the
  Keeper approves, your Hive finishes joining on its own — even with the browser
  closed.
- **Jira is optional for joining.** Join and receive Swarm tasks without a Jira
  account, and connect only the projects you actually use.
- **One Apiary home.** Invitations, membership, shared setup and next steps are
  together on the Apiary page.
- **Your Hive, recognised.** Reuse Jira or Microsoft profile details, review them
  before sharing, and reuse your saved identity for feedback.
- **Easier worker setup.** Manage trusted project folders, discover repositories,
  and use paths relative to your Hive's home directory.
- **Shared work stays current.** Task lifecycle changes reach member boards, and
  finished work moves into optional history instead of crowding open work.
- **Clearer waiting reasons.** Queues explain the last scoped terminal-delivery
  check and link the ownership and prerequisites involved.
- **Lighter routine status.** Detailed Queen review data is fetched on Queues
  rather than carried through every ordinary status refresh.

### Fixes
- Restored scrolling in Apiary management, and navigation to setup sections.
- Preserved your reviewed identity when creating an Apiary.
- Recovered opening the Apiary view when membership had already been saved.
- Made enrollment failures and retries visible; progress survives a restart.
- Kept optional Jira configuration separate from shared-work recovery problems.
- Corrected member-owned claim reads through the Keeper.
- Preserved complete shared-task lifecycle states while synchronising.
- Refreshed shared-task boards through durable change notifications.
- Separated active shared work from retained completed history.
- Labelled unavailable and retained member observations, and told an empty
  Keeper observation apart from a missing one.
- Kept worker setup errors from breaking the form, and made folder discovery
  retryable.
- Stopped failed provider checks from reporting availability, or "no updates",
  when the check itself did not run.
- Paused browser enrollment observation while the tab is hidden; joining
  continues on the server.
- Preserved a terminal refusal across a changed native question retry.

## 1.7.1

Apiary onboarding you can finish without rejoining, plus two dark-mode and
terminal fixes reported from the field.

**Before upgrading:** nothing. The installer takes a verified database backup
before it migrates anything, and checks that backup can still be opened by the
release it would roll back to. This release migrates schema 159 to 164.

**Workers are not stopped.** The worker-engine protocol is unchanged at 17, so
this installs as an ordinary update and running terminals keep their sessions.

### New features
- **Edit your Hive's shared profile after joining.** Changing the name or email
  other Hives see no longer means leaving and rejoining an Apiary.
- **The member list says how fresh it is.** A roster shows when its snapshot was
  issued, warns when the list may be incomplete or could not be checked, and
  flags a snapshot past its verification window — instead of presenting an old
  or partial list as a verified current one. It is a saved snapshot, not live
  presence, and says so.
- **Retry Apiary synchronization in place.** A member Hive stopped in an
  incompatible state can request a retry that keeps its membership, credentials
  and failure history. Nobody has to remove and rejoin to recover.
- **Signed member directories.** Public profiles are revisioned and signed, and
  directory exchange is bounded and verified between Hives.

### Fixes
- Dark mode: controls that set a background but no colour drew near-black text,
  which is why queue items were hard to read until you hovered them. Reported as
  issue #71 and fixed at the root — the theme now declares its colour scheme, so
  every unstyled control follows it rather than the browser's light default.
- Switching workers no longer paints the previous worker's connection status for
  a frame before settling. Reported as issue #72.
- Temporary Keeper failures stay retryable instead of reading as an incompatible
  version, and a stale catalog is distinguished from verified readiness.
- Invitation status reads are bounded, confirmed results are retained, and a
  saved Hive approval is distinguished from a refresh failure.

### Known limitations
⚠️ **The Apiary onboarding work in this release has not been validated against
live Hives.** `docs/95-apiary-onboarding-validation-handoff.md` lists six checks
— an in-place upgrade of a Keeper plus two member Hives, recovery of a stopped
member, browser acceptance of the joining flow, and offline/reconnect behaviour
— and only the persistence half of the first has automated coverage. The
in-place database upgrade is tested: a Hive predating these schemas keeps its
membership, Hive and operator identity, and private work. Roster convergence
between real Hives, and the joining screens themselves, have not been observed.

If you run an Apiary, take this release on a Hive you can afford to check by
hand before relying on it. Membership is never deleted by the upgrade, and the
installer's pre-migration backup is verified against the release it would roll
back to.

## 1.7.0

Support, clarifications, and a Queen that keeps moving. These highlights
consolidate 164 commits since 1.6.0; they are the changes you will notice, not
the full list.

**Before upgrading:** nothing. The installer takes a verified database backup
before it migrates anything, and checks that backup can still be opened by the
release it would roll back to. This release migrates schema 150 to 159 and
changes the worker-engine protocol from 16 to 17.

**Every worker session ends during this install.** A protocol change is the one
upgrade that cannot preserve running terminals: the API and the worker engine
are swapped together. Swarm announces it, drains the host, migrates, and brings
workers back — accepting the release from the control room is enough, and no
separate command is needed. Plan a window rather than taking it mid-task.

### New features
- **Ask the operator a follow-up question.** A worker holding a decision can now
  raise a clarification against it, with its own inbox and reply, without that
  request granting any authority the original decision did not.
- **Report a problem with files attached.** Support submissions accept file
  uploads, survive an interrupted send, and can be reviewed, retried once, or
  removed locally — and file intake is gated separately from Hive updates, so a
  broken upload path cannot block an install.
- **Browse task history in pages.** Retained history is readable in bounded
  pages rather than all at once.
- **Saved diagnostics preview before you send them,** and a clipboard that
  refuses now says why instead of failing silently.
- **Queen keeps moving through review.** A claimed review focus survives retries
  and API recovery, rotates on a stable bounded policy, and no longer stalls on
  removed cursors or an unchanged task order.
- **Workers come back to the session they left.** Maintenance returns retain the
  exact source session, and an all-session maintenance admission is prepared
  atomically. (after the worker engine update)

### Fixes
- Queue task titles are readable in dark mode again.
- Queues is reachable from quick navigation; decision history is no longer
  confused with current attention; linked-item navigation respects reduced
  motion.
- Queues offers read-only recovery when observations are unavailable, and keeps
  active explanation waits visible instead of hiding them.
- Everyday Settings are easier to find on desktop and phone; the worker editor
  keeps focus after save and cancel, stays readable on phones, and explains
  itself when there are no repository suggestions to offer.
- Blocking dialogs stay above workspace navigation; mobile destinations appear
  after runtime navigation; terminal search stays above a stable-width output.
- Swarm states uncertainty before restarting workers rather than implying it
  knows, labels stale diagnostic samples as last known, and shows admission
  holds honestly instead of inventing a prompt or wake action.
- Saved sessions recover without a misleading unlock prompt, abandoned passkey
  challenges are bounded and explain recovery, and unsaved support drafts are
  distinguished from retained retries.
- Blocked-task review evidence survives worker session replacement; an explicit
  stop cancels blocked terminal writes safely and serialises against terminal
  control effects.
- Memory and CPU accounting separate process anonymous memory from live cgroup
  figures, diagnostic capacity is kept separate from pressure assessment, and
  API allocator retention is reduced without changing worker policy.

### Known limitations
A Hive still on v0.9.0 cannot take a protocol change through the control room —
that vintage defers the migration using its own installer before the new release
gets control, so it needs a manual `swarm-package migrate-protocol`. Every
version from 1.0 onward installs this normally.

## 1.6.0

A more comfortable daily-driver Hive: clearer decisions, better terminal
handoffs, and more observable coordination. These highlights consolidate 491
commits since 1.5.0, not completion of the full maturity program.

**Before upgrading:** nothing. The installer takes a verified database backup
itself, before it migrates anything, and checks that backup can still be opened
by the release it would roll back to. This release migrates schema 124 to 150
and changes the worker-engine protocol from 10 to 16.

**Every worker session ends during this install.** A protocol change is the one
upgrade that cannot preserve running terminals: the API and the worker engine
have to be swapped together. Swarm announces this, drains the host, performs the
migration, and brings workers back afterwards — you do not need a separate
command, and accepting the release from the control room is enough. Plan a
window rather than taking it mid-task.

### New features
- **Needs You, simplified:** clearer recommendations and quick answers, with
  **Say something else** whenever you want to give your own response.
- **Queues by next owner:** see who has the next move, grouped by worker, with
  waiting reasons, prerequisites, and recorded hold dates.
- **Resume Here:** explicitly move terminal control between devices while the
  other view stays read-only (after the worker engine update)
- **Night Watch on a schedule:** configure a time zone and overnight window,
  override it manually, and return to daytime behavior on desktop activity.
- **Reachable without being at your desk:** phone use and locked-desktop
  presence are distinguished from actively working in a terminal.
- **Task prerequisites:** record and inspect dependencies directly on tasks,
  rather than leaving the relationship buried in notes.
- **Less routine review friction:** eligible work can complete from verified
  evidence without waiting for a separate Queen approval.
- **Shared operator decisions:** Queen can link an existing decision to related
  work within its original scope instead of asking the same question again.
- **Verifiable operator instructions:** supported authored submissions carry
  source evidence that Queen and workers can check.
- **Browser-aware diagnostics:** distinguish local delays from server evidence
  and inspect bounded terminal connection and rendering timings.
- **Developer dogfood history:** development builds can retain bounded,
  content-free browser evidence for comparisons across builds.
- **Database recovery tools:** bounded daily snapshots, visible backup failures,
  and offline restore checks that preserve corruption evidence.

### Fixes
- Reduced redundant background polling, hidden-window refreshes, and obsolete
  terminal controllers that added browser work over time.
- Reduced task refresh payloads and indexed task-history lookups so settled
  work does not continually weigh down the active board.
- Fixed overlapping text in Claude's multi-question AskUser screens on mobile.
- Stabilized terminal geometry during mobile keyboard and composer use.
- Preserved mobile composer drafts and attachment intent through disconnects.
- Made interrupted attachment selection and upload recovery visible and
  cancellable; incomplete clipboard data no longer breaks attachment handling.
- Prevented mobile toolbar keys from interleaving with a composer submission.
- Kept healthy terminal sockets open while validated snapshots are applied,
  and tied render confirmation to the socket that supplied the data.
- Cancelled obsolete render and fit work when leaving a terminal; failed GPU
  renderers can recover without abandoning the whole control room.
- Preserved explicit conversation choices across worker restarts and retained
  conversation evidence when a session stops (after the worker engine update)
- Kept the selected worker visible when its underlying session is replaced.
- Fixed blocked-to-Ready transitions so additional work can wait without
  preempting a worker's current active task.
- Rebriefed cleared blocked work and removed obsolete holds from former
  assignments instead of leaving tasks silently stranded.
- Routed unstructured blocking explanations back to Queen for reassessment,
  while keeping ordinary active work out of waiting piles.
- Removed age-only stalls and conversation-history uncertainty from Needs You;
  pending operator decisions can be opened directly from Queues.
- Preserved confirmed Queen reviews across App/API updates and gave fresh
  review checks priority over unchanged investigations.
- Improved bounded briefing submission and recovery, including wrapped paste
  markers, while retaining protection for active work and operator input.
- Restored workers' access to their own completed-task evidence and history.
- Prevented Jira reconciliation from restoring removed work or treating
  dismissed work as a new workflow conflict.
- Joined background deliveries during graceful API shutdown and retained
  binaries still needed by the running worker engine.
- Repaired migration collisions from the earlier schema 124 release and
  rejected empty or damaged backup candidates before restoration.
- Required explicit experimental-provider admission and kept experimental
  workers out of unattended Night Watch startup.

### Known limitations

Automatic rolling engine updates, full unattended backlog recovery, and
sustained browser-performance acceptance remain in progress. A slow reconnect
of about 4.3 seconds was observed during release checks. Android/iOS background
and camera/gallery behavior still need broader real-device verification.
The unfinished BFG Admin support integration is not included.

## 1.5.0

⚠️ **This release migrates your database (schema 124).** A tarball install is not
covered by the backup guard, so copy `swarm.sqlite3` before upgrading.

### New features
- Reporting a bug about Swarm now works on a fresh install. Every release before
  this one shipped without the credential that files the report, so the dialog
  told you to obtain a GitHub token yourself — on a packaged release, which is
  exactly what it was meant to spare you.
- Ops tickets: a scoped, durable intake with deployment progress, reachable over
  MCP under an integration identity.
- A resolved decision now says whether the thing it authorised has actually
  happened, so a ruling nobody carried out stops reading like one that was.
- Work you have reviewed that is waiting on a ruling is filed as yours rather
  than Queen's, so it stops sitting in a queue nobody owns.

### Fixes
- "What needs you" no longer lists workers that have never run. Five of eight
  rows were workers with no conversation history at all, which is the ordinary
  state of a worker that has never started and nothing you could act on.
- A project directory Swarm cannot read is now reported as a fault instead of
  disappearing among those never-run workers. It is a permissions problem and
  the one case in that group somebody can fix.
- The queues screen scrolls.
- Claiming that a task had nothing to deploy now requires saying what it built
  first — an empty list is a valid answer. Previously reporting your commits was
  the only way to get that claim refused, and staying silent always passed.
- Approving such a claim when none was recorded now says the claim is missing
  rather than blaming the reason you wrote.
- The engine-behind notice says that a background timer will install it without
  asking, how many sessions it costs, and that workers do not come back.
- Decision and task records are each read through one projection, so a missing
  column fails loudly instead of returning a plausible wrong answer.
- Both dependency-audit checks now fail on findings rather than on a registry
  outage or a toolchain that will not build.

## 1.4.1

**Swarm stopped guessing whether Claude still has a worker's conversation, and
asks Claude instead.** No schema change and no protocol change, so this is an
ordinary `update` and your workers keep running.

### Fixes
- A worker can no longer be left unable to start because Swarm and Claude
  disagreed about whether its conversation still exists. Swarm decided this by
  looking for the transcript file itself — in its own configuration directory,
  which is not always the one Claude uses. When the two differed it concluded the
  conversation was gone, reused the pinned id for a fresh one, and Claude refused
  an id it still held. The worker then did not start at all, which is the exact
  failure that check existed to prevent.

  Claude is now asked directly, from the process that actually launches it, so
  the answer cannot disagree with the thing it is predicting. A conversation
  Claude genuinely no longer holds still starts fresh under the same id — a lost
  thread rather than a lost worker — and anything other than a clear "no such
  conversation" resumes, so an unanswered question is never mistaken for
  permission to reuse a live id.

## 1.4.0

**A Codex worker can reach the board, and a claim that nothing shipped can be
taken back.** This one carries a schema change (123), so copy your
`swarm.sqlite3` before installing. No protocol change, so your workers keep
running and this is an ordinary `update`.

### New features
- A worker can withdraw a no-deployment claim that has stopped being true. Until
  now a claim was a permanent fact about a moment: a worker who realised its own
  claim was wrong — or whose investigation ticket was later turned into build
  work — had two options and both were false, leave it standing or record another
  one. "There is no valid claim on this task" could not be said at all, and one
  claim on the board still carries a note whose first line reads DO NOT APPROVE
  THIS CLAIM because a note was the only instrument there was. Withdrawing puts
  the task back in front of Queen as work with no evidence, which is what it
  actually is. The claim and its reason stay on the record, marked withdrawn.
- Queen can take back an approval, which is the case that was invisible. Agreeing
  to a claim is the single act that removes a task from the detector watching it,
  so an approval given before somebody noticed the claim was false left the task
  looking settled with nothing watching it.

### Fixes
- A Codex worker now starts with its swarm tools instead of no connection to the
  board at all. It received its assignment notification, could not open the task
  or read the brief, and correctly stopped rather than guessing — so the work sat
  untouched with nothing saying anything was wrong. The reported workaround was
  putting the whole brief in the task title, because the notification was all it
  could see.
- An email reply can no longer be sent on the strength of a no-deployment claim
  whose own author has retracted it.

**Sessions already running will not see the new tool until they reconnect.** A
session caches its tool list when it connects, so restart a worker if you want it
to be able to withdraw a claim today.

## 1.3.1

**Interface fixes, all from watching one operator use it for an evening.** No
schema change and no protocol change, so this is an ordinary `update` and your
workers keep running.

### Fixes
- Swarm no longer repaints the worker roster sixty times a second. A pulsing
  ring on every busy worker was animating a property the browser cannot
  composite, so the page burned CPU continuously with nothing happening on it —
  measured at 15% in Edge on an idle tab.
- Dragging a non-image file into a terminal now puts a usable reference in the
  prompt. It previously left a single space: the file uploaded, the reference
  was swallowed, and the turn could be sent believing something was attached.
- The worker engine card says "No worker engine update is needed" when none is,
  instead of showing two different version numbers and explaining underneath
  that they do not mean what they look like.
- Force worker reload is now under its own heading saying it is not the worker
  engine. It restarts sessions so a changed tool surface reaches them, which is
  a different thing for a different reason.
- "What needs you" holds only what you can act on. Queen's unjudged work and
  briefings waiting their turn moved to Queues, where they were always meant to
  live, and the count on the tab now matches the cards on the page.
- A worker that has gone quiet on a task now shows the notes it recorded while
  going quiet, so a stalled-looking row can be told from a busy one without
  opening the task.

## 1.3.0

**Broadcasts and worker messages now actually send themselves.** Carries three
schema migrations (120, 121, 122) — **copy your `swarm.sqlite3` before
installing.** No protocol change, so this is an ordinary `update` and your
workers keep running.

### New features
- A terminal is left alone for five minutes after Swarm writes to it. Messages,
  briefings and outcomes that arrive during that window are saved up and
  delivered together, so a busy worker is interrupted once instead of at every
  pause it produces. Operator broadcasts still go straight through.
- The lifecycle tool description now lists which moves each state allows, and
  which are refused. It is generated from the rules rather than written beside
  them, so it cannot drift. (Agents read it when their session next reconnects.)

### Fixes
- An operator broadcast now presses its own Enter. It was being typed into every
  worker's prompt and left sitting there unsent, so the operator had to go to
  each terminal and press Enter by hand.
- A broadcast follows a worker that restarts instead of being aimed at the
  session that existed when you sent it, and one that cannot be delivered
  expires with a reason instead of waiting silently forever.
- A worker message that could not be confirmed is now submitted rather than
  typed a second time underneath itself.
- A delivered message records which session took it, so a message read by a
  session that has since exited can be told apart from one the worker acted on.
- The worker card counts work that is finished and waiting to ship, and stops
  presenting it as what that worker is currently doing. A worker with 25
  unshipped tasks was showing one of them as its current task while its actual
  review and blocked work sat behind a "+31".
- The worker engine card explains a version gap that is not really a gap,
  instead of offering an update that changes nothing.

## 1.2.1

**Fixes a 1.2.0 defect that leaves the worker engine stuck.** No schema change,
no protocol change. If your engine card says "Update ready · restart required"
and pressing the button spins and then reverts, this is the release that fixes
it.

### Fixes

- The worker engine update works when your running engine is too old to report which sessions are busy — which is exactly the case on the first upgrade to a build that reports them. The timer deferred and the card refused, so the engine could not update by any route, and nothing said why. The card now proceeds, saying loudly what it could not verify, which is what it always claimed to do.

## 1.2.0

**This one migrates your database (schema 113 to 119) and needs your workers to
reconnect. Copy `swarm.sqlite3` before installing — the automatic pre-update
backup covers a reload from a checkout, not a tarball install.** The protocol is
unchanged, so the install itself leaves running workers alone.

### New features

- Finished work that has shipped nothing yet rests in **Awaiting Release** instead of sitting in Review pretending to need a decision. It closes itself when a deployment is recorded, with nobody clicking.
- Queen and a worker can now message each other about a task, and the exchange is kept on the task rather than lost in a terminal. A worker can raise something unprompted, not only answer.
- **Tell every worker** in the header says one thing to every running worker at once. It waits until each terminal is resting, and it reports how many it reached and how many had no live session — so you are never told everyone heard you when they did not.
- **Queues** groups open work by who owes the next move, so a growing pile is attributable instead of anonymous.
- **Force worker reload** on the worker engine card reconnects every worker. Needed after an update that changes an agent tool, which the engine status cannot show you.
- The worker engine card now warns when live sessions are holding an older tool list than this build serves, including when it cannot confirm what they hold.
- Recording a deployment can say it delivered only PART of a task, so shipping half of something no longer closes the whole ticket.

### Fixes

- Messages from Queen actually submit. They were being typed into the worker's prompt and left there unsent, while the board recorded them as delivered.
- A worker's reply to Queen is delivered at all. The channel was one-way, so replies sat unread for up to 76 minutes.
- The busy-worker refusal names which task is holding the slot instead of leaving you to guess from the board.
- The worker engine card says which build is **Running** rather than labelling it "Installed", which is the one thing it certainly was not.
- The board no longer re-sends every task on every change. It carried 1.7 MB per refresh and now carries 188 KB, and completed work is no longer rebuilt behind a collapsed panel.
- Dropping a docx, an mp4 or any other non-image file leaves a visible reference in the prompt instead of a bare space that looked like nothing had happened.
- The worker engine fingerprint notices changes in the shared crates the engine actually links, so an engine update is no longer missed. Expect one engine restart on this release for that reason alone.

## 1.1.2

**No schema change, no protocol change, and your workers keep running.**

### New features

- **Reporting a bug about Swarm no longer needs any setup.** Filing feedback
  used to work only if whoever installed Swarm had gone and got a GitHub token
  of their own — and until they did, the dialog quietly offered only "Save to
  this Hive", which looks like a choice rather than an install that cannot
  reach the project. A release now carries its own credential for the Swarm
  repository, so a fresh install can file straight away. Setting
  `SWARM_GITHUB_REPOSITORY` and `SWARM_GITHUB_TOKEN` still wins if you want
  your own destination, and reports from your Hive stop going out under
  whoever's token happened to be configured
- **A Swarm that genuinely cannot file now says so**, in the dialog, before you
  write the report rather than after

### Fixes

- **Attaching a file tells you it worked, and which file.** The confirmation
  existed but had no styling at all, so it rendered as grey text in a busy
  toolbar — a file that attached correctly looked exactly like one that had
  done nothing. It now reads as "Added yourfile.mp4 · press Enter to send"
- **A dropped video, tar or gzip arrives as what it is.** Anything Swarm did
  not recognise was stored with a `.bin` name, so a worker was handed a file
  with no hint what it held. This does not let a worker watch a video — it
  stops the file arriving anonymous
- **A Word document or PowerPoint deck is no longer stored as a spreadsheet.**
  All three Office formats were being written with an `.xlsx` name, which fails
  later looking like a corrupt file rather than a mislabelled one
- **The "waiting on you" card on Needs you can be read.** It now says whose work
  each item is, groups by worker, and puts the reason in a short label instead
  of repeating the same sentence down the list. Eleven items used to wrap into
  a ragged column with nothing to scan

## 1.1.1

**An easy one: no schema change, no protocol change, and your workers keep
running.** Everything here is the phone and the feedback dialog.

### Fixes

- **Attaching a file on a phone stops failing silently.** Opening the picker
  puts this page in the background, which drops the terminal connection — and
  the attachment was then discarded without a word, so it worked or it did not
  and nothing said which. Uploading never needed that connection: the file now
  uploads regardless and is added the moment the terminal is back
- **A file too large to send says so before uploading it**, naming the file and
  the limit, instead of running the upload to the end and failing with nothing
  legible. This is what a phone video usually does — one minute is commonly ten
  times the limit
- **The phone stops offering to attach a video.** It never could use one, and
  the picker was simply not saying what it takes. Photos, logs, CSVs, PDFs and
  the rest are unchanged
- **A picker that comes back with nothing now says so.** Occasionally a phone
  discards the page while its file picker is open, and nothing arrives; that
  used to look identical to a working app doing nothing
- **The feedback dialog stops changing its own button.** It could read "Save to
  this Hive" and then become "Send to GitHub" a moment later, while the dialog
  worked out whether a GitHub account was connected. Those are different
  destinations and it should never have claimed one before knowing. It now says
  it is still checking
- **One button in that dialog is clearly the main one.** Two of the three were
  competing for it

## 1.1.0

**Your workers keep running through this one.** The terminal protocol did not
move, so this installs with `update` and leaves live sessions alone.

**Copy your database first.** This carries schema migrations **110, 111 and
112**, and two of them rebuild a table rather than adding one — including
`tasks`, which forty-three other tables point at. A tarball install migrates
without taking its own backup:

    cp ~/.local/state/swarm/swarm.sqlite3 ~/swarm-database-backup.sqlite3

The upgrade has been run on a real database with real work in it — 409 tasks
and 3102 activity records came through unchanged — but yours is not that one,
so take the copy.

### New features

- **Work you gave up on can be closed as abandoned.** Until now the only way to
  close anything was to complete it, which asked what evidence showed the work
  was running — a question that has no answer for work nobody finished, and one
  you were answering by hand. Abandoned never asks it
- **Finished work that had nothing to deploy now closes itself.** An
  investigation that produced no commits, or a change that only touched
  documentation, is settled by Swarm on the facts rather than waiting for you to
  confirm it
- **A worker records which commits its task produced**, and Swarm checks them
  against your repository — whether each one exists, whether anything still
  reaches it, and what it touched. That is what makes "there was nothing to
  deploy" something Swarm can establish rather than something it is told
- **Needs you now says how much finished work is waiting on you**, and why each
  piece waits: it built code and recorded no deployment, nobody reported what it
  produced, or somebody claimed nothing shipped and no one has agreed
- **A claim that nothing was deployed is refused when the commits disagree**,
  and the refusal says what to do instead

### Fixes

- A worker whose terminal could not be read is no longer reported as a worker
  with nothing running. Those are different things, and saying the second when
  the first is true sent people to check on workers that were perfectly fine

## 1.0.2

**Workers keep running through this one**, and there is no schema change.

### New features
- What's New can show you the releases before the one you just took. An
  **Earlier releases** button under the new notes opens the rest of the history
  your Hive already carries, each labelled with its version
- **Settings → Updates → Release notes** opens that same panel whenever you
  want it. Until now What's New appeared once after an update and was gone for
  good the moment you dismissed it

## 1.0.1

**Workers keep running through this one**, whichever version you are coming
from, and there is no schema change.

### Fixes
- What's New shows the release notes as they were written. 1.0.0 was the first
  release whose notes used bold and inline code, and the panel printed the
  asterisks and backticks instead of applying them
- The What's New panel is much wider. It asked to be 760px and had been
  overridden to 440px since the day it was written, so it has always been
  narrower than intended — it is now up to 980px, and still fits a phone
- Emphasis in that panel is now heavy enough to actually read as emphasis

## 1.0.0

**Whether your workers survive this depends on where you are coming from.**
Check which you are on:

    cat ~/.local/lib/swarm/current/VERSION

- **From 0.9.x — your workers keep running.** The terminal protocol did not move
  since 0.9.0, so live sessions are left alone.
- **From 0.8.x — every worker session ends.** You are on the older terminal
  protocol, and the app and the worker engine have to be swapped together. The
  command is the same; there is nothing extra to run. Workers set to start
  automatically come back on their own, and the rest need waking from the roster.

**Copy your database first.** This carries schema migrations 104 through 109 —
six of them, the largest jump any release has asked for. A tarball install
migrates without taking its own backup:

    cp ~/.local/state/swarm/swarm.sqlite3 ~/swarm-database-backup.sqlite3

### New features

- **Feedback goes to GitHub.** The feedback dialog now files a real issue on
  the repository, and tells you where it went — including when it could not get
  there, instead of silently keeping it local
- **Connect your own GitHub account** from the feedback dialog itself, so the
  issue is filed as you and the answer comes back to you when it is closed.
  Connecting takes a code and a browser tab; nothing is typed into Swarm
- **Without a connection you still get to file.** The issue goes up anonymously
  and says so in its own footer, so nobody waits for a reply that has no address
  to arrive at
- **A connection that lapsed renews itself** in the background, and says plainly
  when it cannot rather than failing at the moment you try to use it
- **Issues come back as work.** An issue opened on the repository arrives as a
  draft task for the queen to judge, rather than needing to be copied across by
  hand
- **The phone can wake and sleep a worker**, and a worker with a wake already in
  flight says so instead of looking dead for four minutes
- **Queen can start a worker directly**, and an assignment that reached nobody
  now says that it reached nobody
- **The control room says when the machine itself is in trouble** — a
  CPU-saturated box no longer reports itself as normal, and a start refused for
  pressure names which pressure refused it
- **Finished work can be recorded as unverifiable** from the panel that asks
  about it, so work that genuinely cannot be verified stops accumulating as an
  open question
- **An outside tool can register, be approved, and be issued a token**, arriving
  on the board as itself so its work is attributable

### Fixes

- Importing email as tasks works again. A long subject line no longer blocks a
  task you titled correctly, an email carrying the same attachment twice no
  longer fails the whole import, and removing a task releases the emails it was
  holding instead of stranding them
- A store failure is reported as what it was. The blanket "temporarily
  unavailable" that swallowed every underlying error now records the actual
  cause
- Swarm no longer closes email work that owes somebody a reply, and the check
  that was supposed to guard sending a reply now guards the send rather than the
  draft box
- A task with no email thread says exactly that, instead of blaming its own state
- Refusals name the caller's real problem in twenty-five places that previously
  reported the wrong reason — most visibly, work you cannot see is reported as
  not yours rather than as missing
- **A page load stops replaying the whole event history.** Opening the control
  room on a phone read thousands of entries to show the newest sixteen, which is
  the reason it felt slow and needed a refresh
- A terminal that went quiet while its tab was frozen in the background is now
  replaced when you come back, instead of looking connected and being dead
- A phone no longer resizes or shreds a terminal another device owns, and a
  desktop reopened after a phone session takes its own width back
- The collapsed worker picker keeps one consistent second line and no longer
  throws while drawing, a worker on an active task reads "Working" rather than
  "Resting", and the switcher says which row you are on instead of tinting it
- "Needs you" reads as one column on a phone, ranks what it shows, and its reply
  box is readable without scrolling
- The terminal's Refresh button is called Refresh, and Redraw sits beside Add
  file rather than inside the panel it hides
- The MCP endpoint accepts requests arriving through the tunnel, its 401 says
  where to authenticate, and the consent button works — its redirect was being
  blocked outright

## 0.9.2

**Take this if 0.9.0 or 0.9.1 would not install for you.** Both of them could
fail on a machine where stopping Swarm takes a moment: the update carried on
before the old worker engine had actually shut down, the new one could not talk
to it, and after four minutes the update gave up and rolled itself back. It
reported the failure as a health check problem, which it never was — so nothing
on screen pointed at the real cause.

**It still restarts your workers**, like 0.9.0 and 0.9.1: the app and the worker
engine have to move together. Workers set to start automatically come back on
their own; the rest need waking from the roster.

**Copy your database first.** This carries schema migration 103:

    cp ~/.local/state/swarm/swarm.sqlite3 ~/swarm-database-backup.sqlite3

### Fixes
- An update now confirms Swarm has actually stopped before replacing it, and
  asks again if something has not shut down, rather than assuming and carrying
  on. This is what stopped 0.9.0 and 0.9.1 installing
- A failed update no longer blames the health check for something else going
  wrong, so the message points at the step that actually failed
- The worker engine card no longer reports the engine as current when it cannot
  reach it at all — an unreachable engine now says so

## 0.9.1

**Take this instead of 0.9.0.** It is the same update and it finishes. On a
slower machine 0.9.0 ran out of time waiting for the API to come back, called
the install failed, and rolled itself back — correctly, but repeatedly, so the
update could not be completed at all.

**It still restarts your workers**, for the same reason 0.9.0 did: the app and
the worker engine have to move together. Workers set to start automatically
come back on their own; the rest need waking from the roster.

**Copy your database first.** This carries schema migration 103:

    cp ~/.local/state/swarm/swarm.sqlite3 ~/swarm-database-backup.sqlite3

### Fixes
- An update that changes the worker engine no longer gives up while the app is
  still starting. It used to allow thirty seconds for a step that stops
  everything, swaps both halves, restarts them and migrates the database — then
  report a working install as failed and tell you to read the system log
- The Reload button on the "running an older version" notice now actually loads
  the new version, instead of leaving you on the old page until you did a hard
  refresh yourself
- The bee picker no longer squashes the worker name field into a sliver when
  you edit a worker
- What is New is wider on a desktop screen, where it read as a narrow strip

## 0.9.0

**This update restarts your workers.** It changes the protocol the app uses to
talk to the worker engine, and those two have to move together, so every worker
session ends and starts again. Workers set to start automatically come back on
their own; the rest need waking from the roster. Nothing else in Swarm does
this — ordinary updates leave your terminals alone.

**Copy your database first.** This carries a schema migration, and the backup
that protects a local rebuild does not cover a downloaded release:

    cp ~/.local/state/swarm/swarm.sqlite3 ~/swarm-database-backup.sqlite3

### New features
- Every worker wears a different bee, so one repository's worker can be told
  from another's at a glance. Assigned automatically and changeable per worker
  on the worker page — 23 to choose from
- The control room's own bee is the Queen
- Gemini, Grok and OpenCode can be chosen when creating a worker, labelled
  alpha where you pick them (after the worker engine update)

### Fixes
- A failed update now tells you which step failed and quotes what the failing
  tool actually said, instead of one sentence that was the same whatever went
  wrong. A build that compiled fine and was refused at install used to report
  "did not compile"
- The install card no longer claims "nothing was changed" without checking. It
  reads back what actually happened and says so, including when an install
  stopped partway
- An update that changes the worker engine protocol now installs in one step.
  Before, a Hive would refuse it with no way forward and the only route was
  editing files by hand
- A refused install names the command that fixes it rather than describing one
- A failure whose fix arrived another way stops being reported, so the control
  room no longer offers you a build of the code it is already running
- A pre-update database backup that cannot be verified now says what to do next
- The update no longer prints anything from the one request that carries your
  operator token

## 0.8.19

### New features
- The What's New panel now shows everything since the release you actually
  updated from, so opening the control room on a second machine no longer
  looks like a first install

### Fixes
- A Hive with Outlook registered and no public address starts again, instead of
  exiting on boot and being restart-looped
- A failed update can be recovered from with ordinary commands. The pre-update
  backup no longer needs the API it is protecting, a rollback restores your
  database rather than leaving it ahead of the release, and a service that has
  been crash-looping is reset instead of refusing every later install
- Update checks report the engine your Hive is running, not the one it was
  installed from
