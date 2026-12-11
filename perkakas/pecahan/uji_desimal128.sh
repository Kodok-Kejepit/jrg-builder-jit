#!/bin/sh
# `{:.N}` atas `f128` lawan libquadmath: sh perkakas/pecahan/uji_desimal128.sh [n]
set -e
akar=$(cd "$(dirname "$0")/../.." && pwd)
d=$(mktemp -d)
trap 'rm -rf "$d"' EXIT
cat "$akar/src/llvm/ryu.c" "$akar/src/llvm/pecahan.c" > "$d/p.c"
clang -O2 -ffreestanding -fno-builtin -c "$d/p.c" -o "$d/p.o"
gcc -O2 "$akar/perkakas/pecahan/uji_desimal128.c" "$d/p.o" -o "$d/uji" -lquadmath
"$d/uji" "${1:-300000}"
