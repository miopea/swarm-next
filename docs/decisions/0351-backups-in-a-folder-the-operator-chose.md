# 0351 — Backups in a folder the operator chose

- Status: Accepted
- Date: 2026-12-30
- Asked for by: the operator, on 2026-12-29, after the backups filled much of
  the root disk of the development Hive.
- Amends: ADR 0070 (daily snapshots), ADR 0178 and ADR 0231 (the database a
  rollback replaces). Only where the files are kept changes.

## Context

Every backup was written to `backups` beside the database. Each is a full copy,
about 630 MB on this Hive, and up to thirteen are kept. The root disk is 61 GB.
A second disk had 144 GB free, and the services could not write to it.

## Decision

`swarm-package backup-folder DIRECTORY` chooses the folder. It creates it with
mode 0700, saves `SWARM_BACKUP_ROOT` in `swarm.env`, gives the services a systemd
drop-in so they may write there, and restarts the API. Without the setting
nothing changes.

Every writer and reader uses it: the daily snapshot, the copies before an
update, a restore, a rollback and a migrating reload, their retention, and the
rollback advice. Copies are also prepared there, so a backup no longer needs its
own size free on the disk with the database.

**A chosen folder is never created by a backup.** A disk that is not mounted
shows up as a missing folder. Creating it would put backups back on the root
disk with nothing said. So a missing, unwritable or full folder is a failure:
the daily snapshot records it, which the app shows, and an update stops before
it changes anything.

**One copy falls back.** The database a rollback replaces is kept while the API
is stopped. Refusing there would leave the Hive down, so it goes beside the
database and the command says so.

Earlier backups are not moved. The command names where they are.

## Rejected

- **A placeholder in the unit templates.** An installed release completes a
  prepared migration with its own script, which refuses a placeholder it does
  not know. Every older Hive taking that path would have been stranded.
- **A symbolic link.** With the disk missing it points at nothing, `mkdir -p`
  fails in words that name neither the disk nor the backup, and the sandboxed
  services still may not write to its target.
- **Falling back to the root disk for every backup.** It keeps a copy, but
  refills the disk the operator was clearing, night after night.
- **Fewer pre-update copies on one day.** They are already limited to three,
  and ADR 0178 restores one when it cannot show the schema stayed put.

## Limits

- It is still the same machine. A copy on another disk survives the loss of the
  root disk, not of the machine.
- A release older than this one ignores the setting and uses the old folder.
- The export the API prepares is still written to its private temporary folder
  first, for as long as the download takes.
