#!/bin/sh
# Sapuan tampil pecahan C lawan Rust: sh perkakas/pecahan/sapu_tampil.sh [n-f64] [semua]
# ("semua" menambah 2^32 f32, ±10 menit).
set -e
akar=$(cd "$(dirname "$0")/../.." && pwd)
d=$(mktemp -d)
trap 'rm -rf "$d"' EXIT
cat "$akar/src/llvm/ryu.c" "$akar/src/llvm/pecahan.c" > "$d/p.c"
clang -O2 -ffreestanding -fno-builtin -c "$d/p.c" -o "$d/p.o"
rustc -O --edition 2021 "$akar/perkakas/pecahan/sapu_tampil.rs" -C link-arg="$d/p.o" -o "$d/sapu"
n=${1:-1000000}
"$d/sapu" f64 "$n"
"$d/sapu" desimal "$((n / 4))"
"$d/sapu" urai "$((n / 10))"
[ "$2" = semua ] && "$d/sapu" f32-semua
exit 0
