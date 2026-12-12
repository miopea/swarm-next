# 0211 — The Tasks page: a tab per state over one compact list, its view in the address

- Status: Accepted; amended by ADR 0219 (a Waiting on others tab after
  Scheduled) and on 2026-12-12 (decision 7: the Worker filter has the work
  its repository shares)
- Date: 2026-12-07
- Decided by: the operator, on 2026-12-06. They agreed a tab per state with
  counts over one compact list, each tab's own order, the view kept in the
  address, five more filters, and rows that say how long a task has been
  where it is and what it waits on.
- Amends: ADR 0210 (the Blocked and Scheduled lanes become tabs, not
  sections).

## Context

The Tasks page drew every open task as a full card, in sections one under
another. A live board has about 200 open tasks. A card is several lines tall,
so a screen showed a handful, and work in a later section was found by
scrolling past everything above it. Every section was in queue order, which
answers "what is next" for Ready work and nothing for the rest. A draft is
read for what is new, blocked work for what has waited longest, and work in
Review for what has sat there longest.

A card said when a task was created and updated, not when it reached its
state, which is the time that says whether it is stuck. And a refresh lost
the filters and the order the operator had chosen.

## Decision

1. **A tab per state, over one list.** The tabs are Draft, Ready, Active,
   Blocked, Scheduled, Review and Awaiting release, each with its count.
   Blocked and Scheduled are the two lanes of ADR 0210. Tabs on every width:
   they wrap onto more lines on a phone rather than turning into columns or
   scrolling sideways. Finished work stays below, as it was.
2. **A row is one line, and a click opens the card.** A row says the title,
   the repository, how long the task has been in its state, when it was
   last updated, who holds it (Shared, a worker, or nobody) and its
   priority. A blocked row adds what it waits on in a few words, such as
   "Waiting on Google Play, rechecks Dec 9", and a wait on the operator is a
   way into Needs you. Clicking the title opens the full card under the
   row, one at a time. An open card follows its task when the task moves to
   another state, so a move made from the card, or by a worker while the
   operator reads it, does not lose it. A draft the operator creates opens
   in the Draft tab.
3. **Each tab has its own order.** Draft is newest first, Ready and Active
   are in queue order, Blocked is longest waiting first, Scheduled is
   soonest back first, and Review and Awaiting release are oldest first. The
   sort control can choose another order for any tab. Its new orders are
   newest first, longest in this state, and comes back soonest. Dragging
   reorders a tab only in queue order with no filter, and every other task
   keeps its place in the queue.
4. **The server says where a task is and since when.** The board's task list
   carries two facts the board cannot work out alone. The first is the
   task's repository, read from git's common directory as ADR 0198 reads
   it, so one repository's worktrees are one. The second is when the task
   entered its current state: its latest creation or state change into that
   state in its activity. A correction records a state without moving the
   task, so it does not count. The facts are on the board's list only, like
   the Shared mark.
5. **Five more filters.** Repository, priority, created in the last 24
   hours, Shared, and waiting on the operator. Shared and waiting on the
   operator say who holds work in progress, so they narrow open work only.
6. **The view is kept in the address.** The tab, the order, every filter and
   the open card are kept in the address, so a reload or a shared link shows
   the same view. A value at its default is left out, so a plain board keeps
   a plain address. A change replaces the history entry rather than adding
   one, so Back leaves the page instead of stepping through filters.
   Anything the address names that the board does not know reads as the
   default.
7. **The Worker filter has the work that worker's repository shares.** Added
   on 2026-12-12. Shared work belongs to no worker (ADR 0198), so the filter
   hid it, and a worker's Ready list was the few tasks it had started. The
   list now has both, in ranked order (ADR 0262). The worker's own rows say
   "<name>'s own", and a shared row gives its place in the shared queue. A
   worker's menu opens this list with "Show its Ready tasks".
8. **A line above the tabs says what the open work is.** Added on 2026-12-12.
   The operator read "323 open" beside workers that held far fewer and asked
   what was hidden. A state does not answer how much there is to do: about a
   third could start, and the rest was finished or waiting. The line gives the
   total, then six parts that add up to it: can start, being worked on,
   waiting, checks for later, built but not closed, and drafts. Every open
   task is in exactly one. Ready work behind an unfinished task is waiting. A
   Check is for later only while the check is what holds it. A state the page
   does not know is waiting, so the parts still add up. Choosing a part is a
   filter on every tab, kept in the address like the others, and it opens the
   tab that holds most of that part. The numbers follow the other filters, and
   never the part itself.

## Alternatives considered

- **Columns, one per state.** Seven columns do not fit a phone, and the
  operator asked for tabs on every width.
- **Keep the sections and collapse them.** A collapsed section still puts
  every other state's work above the one being read, and still sorts all of
  them by the queue.
- **Work out the time in the state in the browser.** The browser has the
  task, not its activity. Reading activity per task would be one request per
  row on a 200-task board.
- **Keep the view in browser storage.** Storage is per browser and cannot be
  shared as a link. An address can.

## Consequences

- The board's list costs one more query, about 9 ms over 197 open tasks on
  the live database, and nothing for tasks read anywhere else.
- A task that has no activity row for its current state, which only a
  database written before activity was recorded could hold, reads as in its
  state since it was created.
- Two filters that were removed, "show unassigned/assigned/active/needs
  attention" and the "status" order, are replaced by the tabs and by the
  worker and waiting-on-you filters.
- An address with the view in it carries task and worker ids, which are not
  secret here and already appear in the page.
