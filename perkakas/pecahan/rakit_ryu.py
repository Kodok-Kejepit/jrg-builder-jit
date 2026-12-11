"""Rakit inti Ryu (Ulf Adams, Apache-2.0 ATAU BSL-1.0; dipakai di bawah BSL-1.0) jadi satu berkas C bebas-libc:
`d2d`/`f2d` saja (digit terpendek + eksponen desimal), tanpa `to_chars`, debug, `malloc`.
Pakai: python3 perkakas/pecahan/rakit_ryu.py <folder-sumber-ryu> <commit> > src/llvm/ryu.c"""
import re, sys

src, commit = sys.argv[1], sys.argv[2]
sudah = set()

def baca(nama):
    return open(f"{src}/{nama.split('/')[-1]}").read()

def buang_blok(teks, makro):
    keluar, tumpuk = [], []
    for baris in teks.split("\n"):
        b = baris.strip()
        if re.match(r"#\s*if", b):
            tumpuk.append(b == f"#ifdef {makro}")
            if tumpuk[-1] or any(tumpuk[:-1]): continue
        elif re.match(r"#\s*endif", b) and tumpuk:
            buang = tumpuk.pop()
            if buang or any(tumpuk): continue
        elif re.match(r"#\s*(else|elif)", b) and tumpuk and tumpuk[-1]:
            raise SystemExit(f"#else di dalam {makro} tidak didukung")
        if any(tumpuk): continue
        keluar.append(baris)
    return "\n".join(keluar)

def buang_fungsi(teks, nama):
    m = re.search(r"^[^\n;{}]*\b" + re.escape(nama) + r"\([^;{]*\)\s*\{", teks, re.M)
    if not m: raise SystemExit(f"fungsi {nama} tidak ketemu")
    i, d = m.end() - 1, 0
    while True:
        d += {"{": 1, "}": -1}.get(teks[i], 0)
        i += 1
        if d == 0: break
    return teks[:m.start()] + teks[i:]

def sisip(nama):
    if nama in sudah: return ""
    sudah.add(nama)
    t = buang_blok(baca(nama), "RYU_DEBUG")
    out = []
    for baris in t.split("\n"):
        m = re.match(r'#include "(ryu/[^"]+)"', baris.strip())
        if m:
            if m.group(1) in ("ryu/ryu.h", "ryu/digit_table.h", "ryu/d2s_full_table.h", "ryu/f2s_full_table.h"): continue
            out.append(sisip(m.group(1)))
        elif re.match(r"#include <(assert|string|stdlib|inttypes|stdio|intrin)\.h>", baris.strip()):
            continue
        else:
            out.append(baris)
    return "\n".join(out)

# Seri tepat (digit terbuang tepat 5, sisanya nol): Ryu membulatkan GENAP, `Display` Rust ke ATAS — acuan menang.
GENAP = "if (vrIsTrailingZeros && lastRemovedDigit == 5 && vr % 2 == 0) {"
def seri_ke_atas(t):
    if t.count(GENAP) != 1: raise SystemExit("aturan seri genap Ryu tidak ketemu tepat sekali")
    return t.replace(GENAP, "if (0) {")

# Satu jalur di semua sasaran: `__int128` (kode runtime dikompilasi clang, juga di MSVC), bukan intrinsik `<intrin.h>`.
MSVC_128 = "#if defined(__SIZEOF_INT128__) && !defined(_MSC_VER) && !defined(RYU_ONLY_64_BIT_OPS)"
MSVC_INTRIN = "#elif defined(_MSC_VER) && !defined(RYU_ONLY_64_BIT_OPS) && defined(_M_X64)"
def satu_jalur(t):
    if t.count(MSVC_128) != 1 or t.count(MSVC_INTRIN) != 1: raise SystemExit("syarat __int128/MSVC Ryu berubah")
    return t.replace(MSVC_128, "#if defined(__SIZEOF_INT128__)").replace(MSVC_INTRIN, "#elif 0")

d2s = sisip("ryu/d2s.c")
for f in ["to_chars", "d2d_small_int", "d2s_buffered_n", "d2s_buffered", "d2s"]:
    d2s = buang_fungsi(d2s, f)
d2s = satu_jalur(seri_ke_atas(d2s))
f2s = sisip("ryu/f2s.c")
for f in ["to_chars", "f2s_buffered_n", "f2s_buffered", "f2s"]:
    f2s = buang_fungsi(f2s, f)
f2s = seri_ke_atas(f2s)
print(f"""/* DIRAKIT OTOMATIS oleh perkakas/pecahan/rakit_ryu.py dari Ryu (github.com/ulfjack/ryu, commit {commit}),
 * Copyright 2018 Ulf Adams, dipakai di bawah Boost Software License 1.0 (src/llvm/LISENSI-ryu.txt). Cuma `d2d`/`f2d`;
 * jangan disunting tangan — ubah perakitnya. */
#define RYU_OPTIMIZE_SIZE
#define assert(x) ((void)0)
#define memcpy __builtin_memcpy
""")
print(d2s)
print(f2s)
