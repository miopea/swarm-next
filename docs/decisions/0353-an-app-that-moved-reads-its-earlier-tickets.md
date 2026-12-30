# 0353 — An app that moved to a new folder still reads its earlier tickets

- Status: Accepted
- Date: 2026-12-30
- Amends: ADR 0072 (read access requires the original ticket workspace to match
  the current source mapping).

## Context

An integration's app is bound to one folder, and it could read a ticket only
while that folder was the one the ticket was filed from. On 2026-12-30 an app's
repository moved. Its binding followed, and every ticket it had filed answered
`not_found`. Nothing could say that the folder had moved.

## Decision

1. **A binding may name its former folders,** in `former_workspaces`, at most
   eight. The app reads tickets filed from its current folder or one of those.
2. **They are for reading only.** A new ticket goes to the current folder.
3. **Nothing else widens.** The integration, app and request must still match,
   so a former folder never opens another app's tickets, even when that app is
   bound to the same folder. An unlisted folder is refused as before.
4. **The person who keeps the private file states the move.** Swarm does not
   infer one, because a changed folder may equally mean a different project.

## Alternatives considered

- **Drop the folder check.** Rejected: rebinding an app to a different project
  would leave the old project's tickets readable.
- **Rewrite the folder on the stored tickets.** Rejected: it is where the ticket
  came from, and the stored digest of the command includes it.

## Consequences

- A ticket filed before the move and submitted again after it is still refused
  as `submission_conflict`. It is not filed twice, and its progress can be read.
- A malformed list refuses the whole file, like any other malformed mapping.
- A Swarm older than this ignores the field.

## Evidence

- `a_former_folder_is_read_from_and_never_filed_to` (domain).
- `a_moved_app_reads_the_tickets_it_filed_from_its_former_folder` (store).
- `ops_mcp_reads_earlier_tickets_once_the_binding_names_the_former_folder` (API).
