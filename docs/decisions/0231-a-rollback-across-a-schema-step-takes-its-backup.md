# 0231 — A rollback across a schema step takes its backup

- Status: Accepted
- Date: 2026-12-08
- Asked for by: Queen, routing a task filed while writing the restore steps
  for a reload that carried a data migration.
- Amends: ADR 0178. `swarm-package rollback` still refuses a database ahead
  of its target. The way out it names is now one command that works.

## Context

`swarm-package rollback` refuses when the live database's schema is newer
than the previous release reads, because that release would not start on it.
Its message said to restore the newest pre-update backup, then roll back.

That pair cannot work for a release that migrated. `restore` verifies its
input with the current release and then starts the current API on it. Both
open the file through `TaskStore::open`, which migrates anything older to the
current schema. The restored database is back at the newer schema, any
backfill step has run again, and the rollback that follows refuses again.
`restore-offline` runs the same verify first, so it migrates too.

Changing which release `restore` verifies with would not help, because the
API it starts migrates the file again. The lifecycle test's stub of
`verify-database` never migrated, so nothing caught this.

## Decision

`swarm-package rollback BACKUP` returns to the previous release with the
backup's data:

1. A private copy of the backup is verified by the previous release. That
   migrates an older backup no further than its own schema and refuses one
   newer than it reads. The operator's file is never opened.
2. The API is stopped. The live database is kept beside the pre-update
   copies, as a rollback keeps whatever it replaces (ADR 0178).
3. The verified copy replaces the live database, and only the previous
   release is started on it.

If that release does not come up healthy, the current release and the kept
database are put back, and the result says whether that recovery verified.

The refusal now names `swarm-package rollback <newest pre-update backup>`.
Choosing the backup stays the operator's call: the command takes the file
they name, and the refusal only suggests the newest pre-update copy.

`rollback` with no argument is unchanged.

## Rejected

- **Restore verifies with the release it will roll back to.** The current
  API starts on the restored file and migrates it anyway.
- **Rollback picks the backup by itself.** The wrong copy silently discards
  work. A command the operator types with the file named keeps that choice
  theirs, at the cost of one argument.
- **Leaving the advice as hand steps** (stop the API, copy the file, remove
  the -wal and -shm, roll back). They work, but they are what this script
  exists to do safely, with the replaced database kept and a failure undone.

## Not proven

Covered by the package lifecycle test, whose `verify-database` stub now
migrates and refuses as the real one does. The test proves:

- the old advice loops;
- the refusal names the new command;
- a backup newer than the target is refused with nothing moved;
- a rollback whose release never answers is undone;
- a rollback with the pre-update backup ends on the previous release, at its
  schema, with the backup's data and the replaced database kept.

Each assertion was shown to fail without its piece of the change. No Hive has
run it against a real database and release pair.
