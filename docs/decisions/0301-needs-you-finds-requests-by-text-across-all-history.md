# 0301 — Needs you finds requests by text, across all history

- Status: Accepted
- Date: 2026-12-16
- Decided by: the operator, 2026-12-16 (UTC): "Also add a text filter on that
  page too", asked with history listing the newest answer first, "otherwise
  you cannot ever find what you are looking for".

## Context

Needs you had one control, Show history. Finding an earlier answer meant
scrolling, and only the newest answers could be found that way at all.

The page reads `GET /api/v1/decisions`. That returns every pending request
and settled ones up to `MAX_DECISION_RESULTS`, 256, newest answer first. On
2026-12-16 this Hive held 7,263 settled requests, read-only from its
database. A filter in the page alone could search 256 of them and miss the
other 7,007, without saying so.

## Decision

1. Needs you has a search box, "Find a request", above the list. It narrows
   the items listed, pending and history, to those whose text contains what
   was typed, ignoring case. The text searched is the item's title, summary,
   reason, suggested action, answer (button, chosen options and note) or
   withdrawal reason, the requester's name and workspace, and each linked
   task's title and workspace. For a wait, it is the task's title, its
   worker, what it needs, the rest of its note and its repository.
2. Pending items are filtered in the page, which already holds every one.
   They are filtered after they are ordered, so an item keeps its place: a
   card does not move when the filter is cleared.
3. With Show history on, the page also asks the server, once typing pauses
   for 300 ms: `GET /api/v1/decisions?history_matching=<text>`. The server
   keeps every pending request and only the settled ones that contain the
   text, in the same fields, and caps and orders them as before. While it
   searches, the settled requests the page holds are filtered and listed.
   Requests the page holds win over the server's copy, so one answered
   since the search was read shows as it is now.
4. A line under the box says how many requests match, as a live region, so a
   screen reader hears each count. It also says when all history is being
   searched, when the search failed and only the newest history was
   searched, and when the search filled the cap, so more may match.
5. When nothing listed matches, the list says "No matching requests", even
   with attention cards above it. Those cards and the count on the Needs you
   tab are not filtered.
6. Opening a request from elsewhere, such as a notification, clears the
   filter so the request can be shown.
7. The server refuses a search over 200 characters with 400
   `invalid_history_match`. A blank one lists the inbox as before.

## Alternatives

- **Filter in the page alone.** Rejected: it could reach 256 of 7,263
  settled requests, and nothing would say the rest were not searched.
- **A full-text index.** Not needed yet. Searching every settled request took
  about 110 ms on this Hive's database, read-only, against 18 ms with no
  search. It runs once each time typing pauses.

## Consequences

- An answer from any time can be found by a word in it.
- Matching ignores ASCII case on the server. The page ignores case in any
  script. A search in another script may find a pending card that the
  server's history search would miss with a different case.
- The server reads more rows for a search, about 110 ms on this Hive, and
  only while history is shown and the box holds text.

## Evidence

- `a_history_search_finds_settled_cards_past_the_inbox_cap` (store): past
  256 newer answers, a search finds a settled card by its title, its answer
  note, or its linked task's title or workspace, ignoring case. A pending
  card stays listed, and a miss lists only it. Two ablations failed it:
  dropping the search clause, and blanking the linked task's text.
- `the_inbox_lists_only_the_history_a_search_names` (API): the query
  parameter narrows the list, a blank one does not, and an overlong one is
  refused.
- Web tests in `DecisionInbox.test.tsx`:
  - a pending card and an answered one are found by their text, and a miss
    shows "No matching requests";
  - the server's matches join the ones the page holds, newest answer first,
    after one search sent once typing paused;
  - a filter never moves a pending card: once cleared, the list is in its
    first order.
  Two ablations failed them: filtering before ordering, and ignoring the
  server's matches.
