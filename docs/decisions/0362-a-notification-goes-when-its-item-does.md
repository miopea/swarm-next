# 0362 — A notification goes when its item does

- Status: Accepted
- Date: 2027-01-01
- Decided by: the operator, in the Swarm Next worker's terminal, 2027-01-01:
  "We need to make sure that if I clear the 'Need You' item, or open 'Need You,'
  or any of the notifications, it clears the notification. Otherwise, it's kind
  of lying to you. Anytime we open Swarm, it should clear all the notifications."
- Amends: ADR 0019 and ADR 0360. Their presence rules, policy and wording stand.

## Context

A notification closed only when it was pressed. One whose item had been handled
on another device stayed up. Nothing recorded that a device had been shown an
item either, so an item nobody had looked at was sent again on a later sweep.

## Decision

1. **Opening Swarm clears that device.** Opening it, bringing it to the front or
   changing page takes down every Swarm notification the device shows. A window
   that shows only one terminal does not count as opening Swarm.
2. **Handling an item clears it everywhere.** Swarm records which device was
   shown which item. Once the item no longer waits, however it was handled, each
   device still showing it is told to take it down. This does not depend on
   presence or on the notification policy.
3. **Looking is not handling.** Opening Swarm on one device leaves another
   device's notification up while its item still waits, because it is still true.
4. **Each item is sent to a device once.** Closing a notification does not bring
   it back. Something new on the item, such as a worker's answer to a question,
   is sent.
5. **A handled notification says "Already handled" for three seconds, silently,
   and then goes.** Browsers expect each push to show something, and put up a
   notice of their own when one does not. With Swarm on screen it just goes.

## Consequences

- The message that clears a notification names only its tag.
- A device that is offline clears when it returns, for up to a day. A push
  service that fails is tried five times, a minute or more apart.
- If the browser stops the service worker within those three seconds, "Already
  handled" stays until Swarm is opened. That is still true.
- Schema 291 adds `notifications_shown`. It is pruned as items are handled and
  when a device is removed.
