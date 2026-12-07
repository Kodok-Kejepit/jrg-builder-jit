#!/bin/sh
# Garis dasar runtime ringan (R0): build dan ukuran `halo`, jam dan callgrind sembilan kernel `benchmarks/llvm`,
# dan bagian instruksi yang jatuh di runtime. Pakai: sh perkakas/runtime_ringan/r0.sh /jalur/absolut/jrgc [keluaran]
# Butuh valgrind; satu kernel ±1–2 menit di bawah callgrind. Rancangannya: dokumentasi/src/llvm/rencana-runtime-ringan.md.
set -eu
JRGC=$(readlink -f "$1")
AKAR=$(cd "$(dirname "$0")/../.." && pwd)
OUT=$(mkdir -p "${2:-$AKAR/target/r0}" && cd "${2:-$AKAR/target/r0}" && pwd)
export JRG_SOPAN=1 JRGC_RUNTIME_DIR="${JRGC_RUNTIME_DIR:-$AKAR/runtime}"
PIN=""; command -v taskset >/dev/null && PIN="taskset -c ${CPU:-0}"
ms() { a=$(date +%s%N); "$@" >/dev/null 2>&1; b=$(date +%s%N); echo $(( (b - a) / 1000000 )); }
terkecil() { sort -n | head -1; }

echo "# R0 $(date -u +%Y-%m-%dT%H:%MZ) — $("$JRGC" --version 2>/dev/null | head -1), beban $(cut -d' ' -f1-3 /proc/loadavg)"
printf 'package main\npub fn main() { wok("halo") }\n' > "$OUT/halo.jrg"
"$JRGC" "$OUT/halo.jrg" --emit-llvm -o "$OUT/halo" --no-run >/dev/null 2>&1
bangun=$(for _ in 1 2 3; do ms "$JRGC" "$OUT/halo.jrg" --emit-llvm -o "$OUT/halo" --no-run; done | terkecil)
cp "$OUT/halo" "$OUT/halo.strip" && strip "$OUT/halo.strip"
echo "halo: build ${bangun} ms (terkecil dari 3), biner $(stat -c %s "$OUT/halo") B, strip $(stat -c %s "$OUT/halo.strip") B"

echo "| kernel | jam ms (terkecil 3) | instruksi | runtime jrg | % | libc mem*/str*/alloc | % | fungsi runtime teratas |"
echo "|---|---|---|---|---|---|---|---|"
for f in "$AKAR"/benchmarks/llvm/*.jrg; do
    k=$(basename "$f" .jrg)
    "$JRGC" "$f" --emit-llvm -o "$OUT/$k" --no-run >/dev/null 2>&1 || { echo "| $k | gagal dibangun |||||||"; continue; }
    jam=$(for _ in 1 2 3; do ms $PIN "$OUT/$k"; done | terkecil)
    valgrind --tool=callgrind --callgrind-out-file="$OUT/$k.cg" "$OUT/$k" >/dev/null 2>&1
    callgrind_annotate --inclusive=no --threshold=100 "$OUT/$k.cg" > "$OUT/$k.txt" 2>/dev/null
    # Baris fungsi: `Ir (pct%)  berkas:fungsi [objek]`. Runtime = C `jrg_*` dan Rust `jrgrt::`; `jrg.*` milik IR program.
    awk 'BEGIN{t=0; r=0; l=0}
         /PROGRAM TOTALS/{gsub(",","",$1); t=$1}
         /^ *[0-9,]+ \(/{ n=$0; sub(/ \[.*/,"",n); sub(/^[^:]*:/,"",n); ir=$1; gsub(",","",ir)
           if (n ~ /^jrg_/ || n ~ /jrgrt::/) { r+=ir; if (c<3) { top=top n " "; c++ } }
           else if (n ~ /^(__)?(mem|str|malloc|free|realloc|calloc|_int_malloc|_int_free)/) l+=ir }
         END{ printf "%s|%s|%.1f|%s|%.1f|%s", t, r, (t>0?100*r/t:0), l, (t>0?100*l/t:0), top }' "$OUT/$k.txt" > "$OUT/$k.ringkas"
    echo "| $k | $jam | $(tr '|' '\n' < "$OUT/$k.ringkas" | paste -sd'|' | sed 's/|/ | /g') |"
done
