#!/bin/sh
# Prints the release platform a Linux binary was built for, read from its own
# ELF header: linux-x86_64 or linux-aarch64 (ADR 0242).
#
# Read from the artifact rather than from the machine or the toolchain, so a
# release names what it actually carries. A bundle's PLATFORM file comes from
# here, and swarm-package refuses a bundle whose PLATFORM is not this machine's.
#
# Usage: elf-platform.sh BINARY
set -eu

[ "$#" -eq 1 ] || { echo "usage: elf-platform.sh BINARY" >&2; exit 2; }
binary=$1
[ -f "$binary" ] || { echo "elf-platform: $binary is not there" >&2; exit 1; }

# The first four bytes are 0x7f 'E' 'L' 'F'. e_machine is the two bytes at
# offset 18, little-endian on both platforms Swarm builds for.
magic=$(od -An -tx1 -N4 "$binary" | tr -d ' \n')
[ "$magic" = 7f454c46 ] || { echo "elf-platform: $binary is not an ELF binary" >&2; exit 1; }
machine=$(od -An -tu2 -j18 -N2 "$binary" | tr -d ' \n')
case "$machine" in
  62) echo linux-x86_64 ;;
  183) echo linux-aarch64 ;;
  *) echo "elf-platform: $binary is built for ELF machine $machine, which Swarm does not release" >&2; exit 1 ;;
esac
