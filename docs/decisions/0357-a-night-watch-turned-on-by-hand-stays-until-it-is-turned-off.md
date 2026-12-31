# 0357 — A Night Watch turned on by hand stays until it is turned off

- Status: Accepted
- Date: 2026-12-31
- Decided by: the operator, 2026-12-31: "when I switch to night mode it doesn't
  stick if i open up settings on desktop after doing it on mobile." Asked which
  they meant, they chose Night Watch, described as: "I'd make a Night Watch you
  turned on yourself stay on until you turn it off."
- Amends: ADR 0018, which said an explicit desktop return ends both a manual and
  a scheduled Night Watch.

## Decision

1. **Turned on by hand, it stays**, on every device, until the operator turns it
   off. Using Swarm on a desktop does not end it. This is what At the Hive and
   Reachable already did.
2. **A scheduled Night Watch still ends** when the operator uses Swarm on a
   desktop, for that night only.
3. **The header's menu turns it on and off**, because it no longer ends by
   itself. Settings, You keeps the same choice.
4. **Turning it off returns to Automatic.** Within the scheduled hours that is
   the scheduled watch, which then ends as in 2.
5. **The Control room's corner wears the night.** *Added 2026-12-31, by the
   operator: "should this area get restyled in a cute/fun way when we are in
   night watch?"* On every page of a desktop, the corner turns night blue, reads
   Night Watch, and the Queen has a nightcap and a lantern. Its moon ends a
   watch turned on by hand. On a scheduled night the moon is only drawn. Phones
   do not show this corner.

## Consequences

- One left on through the day keeps Queen's Night Watch limits and night
  notifications in force. The worker header says Night Watch while it is on.
- The browser reports a key press at once only against a scheduled watch.
  Against one that stays, it would report every key press.
- The morning notice follows the scheduled hours, not the mode, and is
  unchanged. No migration.
