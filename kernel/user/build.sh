#!/bin/sh
# Builds the user programs (needs GNU binutils): sh kernel/user/build.sh
set -e
cd "$(dirname "$0")"
for p in primes fib whereami; do
  as --64 -o /tmp/$p.o $p.s
  ld -T user.ld -static -nostdlib -z max-page-size=4096 -s -o $p.elf /tmp/$p.o
done
ls -l *.elf
