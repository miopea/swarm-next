#!/bin/bash
# Move swap off the /data disk and into compressed RAM (zram).
# docs/specs/disk-bottleneck.md. Run as root from your own SSH session (a worker
# session cannot sudo): sudo bash scripts/swap-to-zram.sh
#
# What it changes:
#   1. installs systemd-zram-generator and writes /etc/systemd/zram-generator.conf
#      (16 GiB zram swap, zstd, priority 100), then starts it
#   2. waits for the disk to be quiet, then turns /data/swapfile off
#   3. sets vm.page-cluster=0 in /etc/sysctl.d/99-zram.conf (no swap readahead on RAM)
#   4. comments out the /data/swapfile line in /etc/fstab (backup kept beside it)
# What it does NOT do: delete /data/swapfile. Remove it yourself after a day without trouble.
#
# Undo:  swapon /data/swapfile; cp /etc/fstab.before-zram /etc/fstab;
#        systemctl stop systemd-zram-setup@zram0; rm /etc/systemd/zram-generator.conf
set -euo pipefail

SWAPFILE=/data/swapfile
say() { printf '\n== %s\n' "$*"; }

[ "$(id -u)" = 0 ] || { echo "run with sudo"; exit 1; }

say "Before"
cat /proc/swaps
free -m | sed -n '1,3p'

# Turning the disk swap off pulls its pages back into memory.
used_kb=$(awk -v f="$SWAPFILE" '$1==f {print $4}' /proc/swaps)
used_kb=${used_kb:-0}
avail_kb=$(awk '/^MemAvailable:/ {print $2}' /proc/meminfo)
if [ "$avail_kb" -lt $(( used_kb + 4*1024*1024 )) ]; then
  echo "Not enough free memory to take ${used_kb} kB back off disk safely; stopping."; exit 1
fi

say "1. zram swap"
if ! dpkg -s systemd-zram-generator >/dev/null 2>&1; then
  apt-get update -qq
  DEBIAN_FRONTEND=noninteractive apt-get install -y -qq systemd-zram-generator
fi
cat > /etc/systemd/zram-generator.conf <<'EOF'
# docs/specs/disk-bottleneck.md (swarm-next): swap in compressed RAM, not on /data.
[zram0]
zram-size = 16384
compression-algorithm = zstd
swap-priority = 100
EOF
systemctl daemon-reload
# The setup unit only formats the device; dev-zram0.swap turns it on, after the
# restart returns. Start that unit and wait on it. A rerun leaves a live zram0 alone.
if ! grep -q '^/dev/zram0' /proc/swaps; then
  systemctl restart systemd-zram-setup@zram0.service
  systemctl start dev-zram0.swap
fi
grep -q '^/dev/zram0' /proc/swaps || { echo "zram0 did not come up as swap; stopping before touching the disk swap."; exit 1; }
echo "zram0 is swap:"; grep zram0 /proc/swaps

say "2. disk swap off"
if grep -q "^$SWAPFILE " /proc/swaps; then
  # Draining reads its pages off /data; do it when that disk is quiet (up to 10 min).
  for i in $(seq 60); do
    io=$(awk '/^some/ {split($2,a,"="); print int(a[2])}' /proc/pressure/io)
    [ "$io" -lt 5 ] && break
    echo "disk busy (io pressure ${io}%), waiting... ($i/60)"; sleep 10
  done
  start=$(date +%s)
  swapoff "$SWAPFILE"
  echo "swapoff took $(( $(date +%s) - start ))s"
else
  echo "$SWAPFILE is already off"
fi

# Readahead off only after the drain: swapoff reads through it, and with none it
# fetched one 4 KB page at a time off /data (1.7 MB/s on 2026-12-21).
say "3. no swap readahead"
echo 'vm.page-cluster = 0' > /etc/sysctl.d/99-zram.conf
sysctl -q -p /etc/sysctl.d/99-zram.conf
sysctl vm.page-cluster

say "4. not back at reboot"
if grep -qE "^[[:space:]]*${SWAPFILE}[[:space:]]" /etc/fstab; then
  cp -p /etc/fstab /etc/fstab.before-zram
  # Judge the edit only against a file that passed before it, so an old warning elsewhere does not undo it.
  verified_before=no
  findmnt --verify --tab-file /etc/fstab >/dev/null 2>&1 && verified_before=yes
  sed -i -E "s|^([[:space:]]*${SWAPFILE}[[:space:]].*)$|# moved to zram (disk-bottleneck.md): \1|" /etc/fstab
  if [ "$verified_before" = yes ] && ! findmnt --verify --tab-file /etc/fstab >/dev/null 2>&1; then
    echo "fstab check failed after the edit; restoring"; cp -p /etc/fstab.before-zram /etc/fstab; exit 1
  fi
fi
grep -n swap /etc/fstab || true

say "After"
cat /proc/swaps
free -m | sed -n '1,3p'
echo
echo "Done. $SWAPFILE is still on disk; delete it after a day without trouble: rm $SWAPFILE"
