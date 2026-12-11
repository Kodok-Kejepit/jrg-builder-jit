#!/bin/sh
# `src/llvm/pecahan128.c` lawan libgcc/libquadmath, bit demi bit: sh perkakas/pecahan/uji_f128.sh [jumlah-kasus]
set -e
akar=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
clang -O2 -ffreestanding -fno-builtin -c "$akar/src/llvm/pecahan128.c" -o "$tmp/p.o"
gcc -O2 "$akar/perkakas/pecahan/uji_f128.c" "$tmp/p.o" -o "$tmp/uji" -lquadmath
"$tmp/uji" "${1:-1000000}"
