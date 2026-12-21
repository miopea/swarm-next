# Disk bottleneck on the Hive machine

Status: Accepted from the operator interview of 2026-12-20. The night cleanup is
applied; swap in memory waits on the operator running `scripts/swap-to-zram.sh`.

Terminals and the browser lag when the `/data` disk saturates. This spec fixes
the two free causes first, measures, and only then decides on anything larger.

## The problem, measured

Machine: Azure `Standard_D16as_v5`, 16 cores, 62 GB. `/data` (`sda`) is a 512 GB
Premium SSD with host caching None. Readings from 2026-12-20, 16:00–16:15 EST:

| Signal | At the lag | Normal that day |
| --- | --- | --- |
| Load average | 20–22 | about 5 |
| `sda` busy | 90–96%, queue 35, 27 ms waits | 7–30% |
| Disk stall (PSI io some, 5 min) | 18% | — |
| Memory stall (PSI memory full, 5 min) | 8% | — |
| Swap-ins / major faults per second | 379 / 345 | 3–5 |
| Memory available | 47–55 GB | — |

Three causes stack:

1. **Swap is on the saturated disk.** `/data/swapfile` (16 GB, in `/etc/fstab`)
   held about 3 GB of idle worker sessions and terminal-host pages. Memory was
   never short; waking a terminal still waited on `sda`.
2. **The daily temp cleanup crawls `/data`.** `systemd-tmpfiles --user --clean`
   applies the 30-day rule in `~/.config/user-tmpfiles.d/disk-hygiene.conf` to
   `/data/claude-tmp` and `/data/claude-archive`. It ran 38 minutes on Dec 18 and
   68 on Dec 19, and starts a day after the last run, so it lands mid-afternoon.
3. **Worker jobs have no limits.** Lint and test runs share one cgroup with the
   terminal host at equal priority.

Not explained: a 51 GB read off `/data` at 15:00–15:10 with no matching timer.

Found later the same evening: `swarm-api`'s 0.7 to 0.9 of a core was its own
coordination pass, not the disk. A release-wait query read every decision for
each task awaiting release, about 4 s a pass, and the store's 2 MB page cache
sent the rest to disk. Fixed in #420 (the query) and #422 (a 256 MB cache). A
pass's median is now about 1.2 s under evening load and 0.6 s when quiet, and
the API's longest pause in a minute of probes fell from 6–9 s to 0.37 s.

## Decisions

| Topic | Decision |
| --- | --- |
| Swap | Replace the disk swap file with compressed RAM swap (zram) |
| Cleanup | Keep the 30-day rule; throttle its disk reads and run it at night |
| Worker job priority | Deferred. Build only if the done-when numbers fail |
| Azure disk | No change yet. Revisit only if the numbers fail |
| Rollout | The worker applies it at a quiet moment; workers keep running |
| Done when | Pressure numbers, below |

## What gets built

### 1. Swap in memory

- zram device of 16 GB, zstd, higher swap priority than any disk swap. The kernel
  has it (`CONFIG_ZRAM=m`, module present for 7.0.0-1020-azure).
- Order: bring zram up, then `swapoff /data/swapfile` while disk stall is low.
  The drain reads about 3 GB back and may cause one last short stall.
- Remove the `/etc/fstab` line so a reboot does not bring disk swap back. Delete
  `/data/swapfile` only after one day without trouble.
- Swap stays on, in memory, because of the 2026-12-18 runaway test (60 GB): with
  no swap the OOM killer fires sooner, and `OOMPolicy=stop` stops the engine.
- `scripts/swap-to-zram.sh` does all of this as root, and stops before touching
  the disk swap if memory cannot take its pages back or zram does not come up.
  It also sets `vm.page-cluster = 0`, since readahead buys nothing from memory.
  Its header gives the undo.

### 2. Cleanup at night, throttled

- User timer override: `OnCalendar=*-*-* 03:00` in place of
  `OnUnitActiveSec=1d`. 04:00 is taken by `repo-health-sweep`.
- Throttle: `IOReadIOPSMax=/dev/sda` on the service. This has no effect today,
  because the user manager is delegated only `cpu memory pids`. It needs a root
  drop-in adding `io` to `Delegate=` on `user@.service`, which takes effect when
  the user manager next starts — in practice the next reboot.
- `ionice` is not an option: `sda` runs with no I/O scheduler.

The night move alone removes the daytime collision. The throttle is the second
layer for when a night run overlaps real work.

Applied 2026-12-20 as
`~/.config/systemd/user/systemd-tmpfiles-clean.timer.d/night.conf`. Its first
night run, 2026-12-21 03:00–03:16 EST, took 16 minutes. The throttle is not
applied: it waits on the root `Delegate=` drop-in.

## Constraint found after the interview

`sudo` does not work from a worker session: the session runs with "no new
privileges". So the worker can apply the timer override itself, but every root
step (zram, `swapoff`, `/etc/fstab`, the `Delegate=` drop-in) has to be run by
the operator, or from a session without that flag. This changes the Rollout
decision for the root steps and needs the operator's word.

## Done when

Over one busy afternoon, read from the 10-minute sysstat records:

- disk stall stays under 5%, and
- swap-ins from disk are zero.

If either fails, reopen the two deferred items in this order: worker commands in
their own cgroup at low CPU and disk weight, then the Azure disk (read caching
or a higher tier, after confirming what the VM size supports).

## Not in scope

- A memory cap or job queue for worker commands.
- Shorter retention, or replacing the age rule with a folder delete.
