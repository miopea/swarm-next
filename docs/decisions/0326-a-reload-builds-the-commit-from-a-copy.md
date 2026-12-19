# 0326 — A reload builds the commit, from a copy nobody edits

- Status: Accepted
- Date: 2026-12-19
- Changes: ADR 0026, which builds the checkout's working files in place.

## Context

A development reload reads the checkout for three to six minutes, and the
checkout is a worker's working folder. Since 2026-08-30, when a file edited
during a build broke the control room, a reload compares the files before and
after the build and installs nothing if they changed.

Of 110 reloads between Dec 8 and Dec 19 on one Hive:

- 1 was refused that way. A worker edited three files while the operator's
  reload was building, and the operator had to press it again.
- 1 was installed although the checkout had switched branch while it built. The
  comparison covered unsaved changes only, and a clean checkout on another
  commit reads the same. The two commits happened to hold the same product
  files.

Nothing tells the worker that a reload is building. Telling them would not be
enough: a message reaches a worker between its steps, so an edit already under
way still lands.

## Decision

1. **A checkout with nothing unsaved is built from a copy of its commit.** The
   copy is a clone in `target/reload/source` that borrows the checkout's
   objects. Each reload moves it to the commit the checkout was on when the
   reload started. What happens in the checkout after that does not reach the
   build. The copy is inside the checkout, so its repository is always named to
   git, never searched for: from a damaged copy, git would find the checkout's
   and reset that.
2. **The copy has its own cargo output, in `target/reload`.** Two folders that
   share one output link each other's crates. It sits inside the checkout's
   `target/`, so `prune-target.py` keeps both under one bound.
3. **The copy uses the checkout's installed web packages, as links.** pnpm may
   not install there, because it would follow the links and rewrite them. A
   build during which the checkout installed other packages is refused.
4. **Unsaved changes are still built in the checkout itself,** because building
   them is what they are there for (ADR 0026). So is a checkout whose installed
   web packages are not the ones its lock file names, and one whose copy cannot
   be made. The journal says which.
5. **A build in the checkout is refused when anything it reads changed:** an
   unsaved change, the content of a file git does not know yet, or the commit.
   A file no build reads, such as a note or a document, no longer counts.

## Consequences

- A worker can go on editing, committing and switching branches during a reload
  of a clean checkout.
- The first reload that uses the copy compiles everything: 5 min 24 s against
  about 3 min 45 s for the one after it, measured on one Hive with others
  working. It takes 1.1 GB of disk.
- Installing other web packages during a reload still makes it refuse.
- A worker who has unsaved changes when Reload is pressed, and goes on editing,
  still makes it refuse. A half-finished change is not something to install.
- The reload that installs this change is still built the old way. The one
  after it is the first to use the copy.

## Removal condition

None.

## Verification

- `test-package-lifecycle.sh` runs a reload while a worker edits, commits and
  switches branch, and reads what was built, from where and at which commit. It
  fails on the script as it was, and when the commit, an untracked file's
  content, the copy's own package folder or the second try at a copy is taken
  out. It also damages the copy in seven ways and checks that a worker's unsaved
  file is still there after each.
- `test-development-builder.sh` covers the output folder and the bound.

## Check

On a development Hive, over the next reloads: each one of a clean checkout is
built from the copy, and none is refused because the source moved.
