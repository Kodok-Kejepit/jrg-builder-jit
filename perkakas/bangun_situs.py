#!/usr/bin/env python3
"""Bangun situs docs/ dari docs/_sumber/.

  dokumentasi/*.md     satu berkas per halaman dokumentasi
  matematika.json      isi kelas Matematika x JRG
  beranda.html         isi halaman depan
  kelas-pembuka.html   pembuka di halaman pertama kelas

Aset tulisan tangan (situs.css, situs.js, kelas.js, praktik.js) tinggal di docs/aset/ dan
tidak disentuh; yang ditulis ulang cuma halaman HTML, aset/cari.js dan aset/kelas-data.js.

Dua bahasa: sumber Inggris di _sumber/en/ jadi akar situs (bawaan), sumber Indonesia di _sumber/ jadi /id/.
Kelas Matematika cuma berbahasa Indonesia dan dibangun sekali di akar.

Pakai dari akar repo:  python3 perkakas/bangun_situs.py [--keluar DIR]
"""
import os
import hashlib
import html
import json
import re
import subprocess
import sys
from pathlib import Path

AKAR = Path(__file__).resolve().parent.parent
SUMBER = AKAR / "docs" / "_sumber"
DOCS = AKAR / "docs"

VERSI = "0.6.5"
REPO = "https://github.com/Kodok-Kejepit/jrg"
SITUS = "https://jrg-lang.org"
SALURAN_WA = "https://whatsapp.com/channel/0029Vb8hf0IJP218v3nO263U"

# Bahasa yang sedang dibangun: "en" (akar) atau "id" (/id/). Teks antarmuka lewat `t()`.
BAHASA = "en"
KAMUS = {
    "Mulai": "Start", "Bahasa": "Language", "Pustaka": "Library", "Perkakas": "Tools",
    "Di balik layar": "Under the hood", "Dokumentasi": "Docs", "Profil": "Profile", "Cari": "Search",
    "Buka navigasi": "Open navigation", "Ganti tema terang atau gelap": "Toggle light or dark theme",
    "Kode sumber di GitHub": "Source code on GitHub", "Lewati ke isi": "Skip to content",
    "Cari di dokumentasi dan kelas…": "Search the docs and the course…", "Kata yang dicari": "Search term",
    "versi": "version", "Pasang": "Install", "Catatan rilis": "Release notes", "Kode sumber": "Source code",
    "Sebelumnya": "Previous", "Berikutnya": "Next", "Halaman berurutan": "Page sequence",
    "Di halaman ini": "On this page", "Navigasi dokumentasi": "Documentation navigation",
    "Dokumentasi JawaRustGo++ (JRG)": "JawaRustGo++ (JRG) documentation", "Dokumentasi JRG": "JRG docs",
    "jalankan dengan jrgc": "run with jrgc", "terminal": "terminal", "Situs": "Site",
    "Butuh thread, berkas, jaringan, atau pustaka sistem yang tidak ada di peramban":
        "Needs threads, files, the network, or a system library the browser does not have",
    "Bahasa Indonesia": "Bahasa Indonesia", "Profil pembuat": "About the author",
    "Saluran WhatsApp JRG": "JRG WhatsApp channel", "Saluran WhatsApp": "WhatsApp channel",
    "Matematika × JRG": "Math × JRG", "Konsep": "Concept", "Kode JRG": "JRG code", "Tips": "Tip",
    "Catatan": "Note", "Hati-hati": "Careful", "Jebakan": "Trap", "Tahukah kamu": "Did you know",
    "Di dunia nyata": "In the real world", "Latihan mandiri": "Practice on your own", "Kuis": "Quiz",
    "bab selesai": "chapters done", "dari": "of", "Daftar bab": "Chapter list",
    "Bab sebelumnya": "Previous chapter", "Bab berikutnya": "Next chapter",
    "Tandai proyek selesai": "Mark project as done",
    "Matematika × JRG — belajar dari nol": "Math × JRG — learn from zero",
}


def t(teks: str) -> str:
    return KAMUS.get(teks, teks) if BAHASA == "en" else teks


def sumber_bahasa() -> Path:
    return SUMBER / "en" if BAHASA == "en" else SUMBER


URUTAN_DOK = [
    ("Mulai", ["index", "pasang", "tur"]),
    ("Bahasa", ["nilai", "kendali", "fungsi", "tipe", "pola", "galat", "modul", "konkuren"]),
    ("Pustaka", ["pustaka", "web", "grafis", "game", "ffi"]),
    ("Perkakas", ["jrgc", "jrgm", "editor", "android"]),
    ("Di balik layar", ["mesin", "memori", "diagnostik", "benchmark", "batasan", "rilis"]),
]

esc = html.escape


def jumlah_builtin() -> str:
    """Jumlah builtin dari `jrgc` yang terbangun — angka di situs diturunkan, tidak diketik."""
    jrgc = AKAR / "target" / "release" / "jrgc"
    o = subprocess.run([str(jrgc), "--daftar-builtin"], capture_output=True, text=True, check=True)
    return str(len([b for b in o.stdout.splitlines() if b.strip()]))


ANGKA = {}
KELUAR = DOCS
HALAMAN = []


def alamat(p: Path) -> str:
    """URL publik sebuah berkas keluaran; `index.html` ditulis sebagai foldernya."""
    rel = p.relative_to(KELUAR).as_posix()
    return f"{SITUS}/{rel[:-len('index.html')] if rel.endswith('index.html') else rel}"


def tulis(p: Path, isi: str):
    if "{BUILTIN}" in isi:
        ANGKA.setdefault("builtin", jumlah_builtin())
        isi = isi.replace("{BUILTIN}", ANGKA["builtin"])
    if "{KANONIK}" in isi:
        isi = isi.replace("{KANONIK}", alamat(p))
        HALAMAN.append(alamat(p))
    if "{BAHASA_LAIN}" in isi:
        isi = isi.replace("{BAHASA_LAIN}", tombol_bahasa(p)).replace("{ALTERNATE}", alternate(p))
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(isi, encoding="utf-8")


def pasangan(p: Path):
    """(berkas Inggris, berkas Indonesia) sebuah halaman."""
    rel = p.relative_to(KELUAR).as_posix()
    if rel.startswith("id/"):
        return KELUAR / rel[3:], p
    return p, KELUAR / "id" / rel


def tombol_bahasa(p: Path) -> str:
    """Tautan ke halaman yang sama di bahasa lain (relatif, jadi pratinjau `file://` tetap jalan)."""
    psg = pasangan(p)
    en = p.relative_to(KELUAR).as_posix().startswith("id/") is False
    tujuan, label, kode = (psg[1], "Bahasa Indonesia", "ID") if en else (psg[0], "English", "EN")
    href = os.path.relpath(tujuan, p.parent).replace(os.sep, "/")
    return (f'<a class="tombol-bahasa" href="{href}" hreflang="{kode.lower()}" lang="{kode.lower()}" '
            f'aria-label="{label}">{kode}</a>')


def alternate(p: Path) -> str:
    psg = pasangan(p)
    if psg is None:
        return ""
    return (f'\n<link rel="alternate" hreflang="en" href="{alamat(psg[0])}">'
            f'\n<link rel="alternate" hreflang="id" href="{alamat(psg[1])}">'
            f'\n<link rel="alternate" hreflang="x-default" href="{alamat(psg[0])}">')


def slug(teks: str) -> str:
    t = re.sub(r"<[^>]+>", "", teks).lower()
    t = re.sub(r"[`*]", "", t)
    t = re.sub(r"[^a-z0-9]+", "-", t).strip("-")
    return t or "bagian"


# ── pewarna sintaks ─────────────────────────────────────────────────────

KATA_KUNCI = set("""package import as pub fn let var const mut return if else while for in loop break continue
match struct enum trait impl self Self spawn go select defer move extern type where true false nil""".split())
TIPE = set("int uint float bool string rune byte i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 usize isize".split())
POLA_JRG = re.compile(r'''
  (?P<kom>//[^\n]*|/\*.*?\*/)
| (?P<str>"""(?:.|\n)*?"""|«(?:.|\n)*?»|"(?:\\.|[^"\\\n])*"|`[^`]*`|'(?:\\.|[^'\\\n])')
| (?P<ang>\b0x[0-9a-fA-F_]+\b|\b\d[\d_]*(?:\.\d[\d_]*)?(?:e[+-]?\d+)?\b)
| (?P<nama>[A-Za-z_][A-Za-z0-9_]*)
''', re.X | re.S)


def warnai_jrg(kode: str) -> str:
    keluar, i = [], 0
    for m in POLA_JRG.finditer(kode):
        keluar.append(esc(kode[i:m.start()]))
        t = m.group(0)
        if m.lastgroup == "kom":
            keluar.append(f'<span class="k-kom">{esc(t)}</span>')
        elif m.lastgroup == "str":
            keluar.append(f'<span class="k-str">{esc(t)}</span>')
        elif m.lastgroup == "ang":
            keluar.append(f'<span class="k-ang">{esc(t)}</span>')
        else:
            sisa = kode[m.end():m.end() + 2]
            if t in KATA_KUNCI:
                kelas = "k-kunci"
            elif t in TIPE:
                kelas = "k-tipe"
            elif sisa == "::":
                kelas = "k-ns"
            elif sisa[:1] == "(":
                kelas = "k-fn"
            elif t[:1].isupper():
                kelas = "k-tipe"
            else:
                kelas = ""
            keluar.append(f'<span class="{kelas}">{esc(t)}</span>' if kelas else esc(t))
        i = m.end()
    keluar.append(esc(kode[i:]))
    return "".join(keluar)


def warnai_sh(kode: str) -> str:
    baris = []
    for b in kode.split("\n"):
        k = re.search(r"(^|\s)#", b)
        if k:
            baris.append(esc(b[:k.start()]) + f'<span class="k-kom">{esc(b[k.start():])}</span>')
        else:
            baris.append(esc(b))
    return "\n".join(baris)


def blok_kode(kode: str, bahasa: str, nama: str = "", keluaran=None, jalan=False, lokal=False) -> str:
    kode = kode.rstrip("\n")
    if bahasa in ("jrg", "jrg-cuplikan"):
        isi = warnai_jrg(kode)
    elif bahasa == "sh":
        isi = warnai_sh(kode)
    else:
        isi = esc(kode)
    label = nama or {"jrg": "jrg", "jrg-cuplikan": "jrg", "sh": t("terminal")}.get(bahasa, bahasa)
    atribut = " data-jalan" if jalan else ""
    keluar = [f'<figure class="kode"{atribut}>',
              f'<figcaption><span>{esc(label)}</span>'
              + (f'<span class="lokal" title="{t("Butuh thread, berkas, jaringan, atau pustaka sistem yang tidak ada di peramban")}">'
                 f'{t("jalankan dengan jrgc")}</span>' if lokal else '') + '</figcaption>',
              f'<pre><code>{isi}</code></pre>']
    if keluaran is not None:
        keluar.append(f'<pre class="keluaran"><code>{esc(keluaran.rstrip(chr(10)))}</code></pre>')
    keluar.append("</figure>")
    return "".join(keluar)


# ── markdown secukupnya ─────────────────────────────────────────────────

def inline(t: str) -> str:
    potong = []

    def simpan(s):
        potong.append(s)
        return f"\x00{len(potong) - 1}\x00"
    t = re.sub(r"`([^`]+)`", lambda m: simpan(f"<code>{esc(m.group(1))}</code>"), t)
    t = re.sub(r"</?[a-z][^>]*>", lambda m: simpan(m.group(0)), t)
    t = esc(t, quote=False)
    t = re.sub(r"\[([^\]]+)\]\(([^)\s]+)\)", lambda m: f'<a href="{m.group(2)}">{m.group(1)}</a>', t)
    t = re.sub(r"\*\*(.+?)\*\*", r"<strong>\1</strong>", t)
    t = re.sub(r"(?<![\w*])\*(?!\s)(.+?)(?<!\s)\*(?![\w*])", r"<em>\1</em>", t)
    return re.sub(r"\x00(\d+)\x00", lambda m: potong[int(m.group(1))], t)


AWAL_BLOK = re.compile(r"(```|#{2,3}\s|\||>|-\s|\d+\.\s|<[a-z])")


def markdown(sumber: str):
    """HTML, daftar (level, id, judul), dan teks polos untuk pencarian."""
    baris = sumber.split("\n")
    keluar, judul, teks = [], [], []
    i = 0
    dipakai = set()

    def id_unik(t):
        s0 = s = slug(t)
        n = 2
        while s in dipakai:
            s, n = f"{s0}-{n}", n + 1
        dipakai.add(s)
        return s

    def ambil_pagar(mulai):
        j = mulai + 1
        while j < len(baris) and not baris[j].startswith("```"):
            j += 1
        return "\n".join(baris[mulai + 1:j]), j + 1

    while i < len(baris):
        b = baris[i]
        if not b.strip():
            i += 1
            continue
        m = re.match(r"```(\S*)\s*(.*)$", b)
        if m:
            bahasa, info = m.group(1) or "teks", m.group(2).split()
            lokal = "lokal" in info
            nama = " ".join(x for x in info if x != "lokal")
            kode, i = ambil_pagar(i)
            keluaran = None
            k = i
            while k < len(baris) and not baris[k].strip():
                k += 1
            if k < len(baris) and re.match(r"```keluaran\b", baris[k]):
                keluaran, i = ambil_pagar(k)
            keluar.append(blok_kode(kode, bahasa, nama, keluaran, jalan=bahasa == "jrg" and not lokal, lokal=lokal))
            teks.append(kode)
            continue
        m = re.match(r"(#{2,3})\s+(.*)$", b)
        if m:
            lv = len(m.group(1))
            teks_j, id_tulis = m.group(2), None
            mi = re.search(r"\s*\{#([\w-]+)\}$", teks_j)
            if mi:
                teks_j, id_tulis = teks_j[:mi.start()], mi.group(1)
            j_html = inline(teks_j)
            hid = id_tulis or id_unik(teks_j)
            dipakai.add(hid)
            judul.append((lv, hid, re.sub(r"<[^>]+>", "", j_html)))
            keluar.append(f'<h{lv} id="{hid}"><a class="jangkar" href="#{hid}">{j_html}</a></h{lv}>')
            teks.append(teks_j)
            i += 1
            continue
        if b.startswith("|"):
            rows = []
            while i < len(baris) and baris[i].startswith("|"):
                rows.append([c.strip().replace("\\|", "|") for c in re.split(r"(?<!\\)\|", baris[i].strip()[1:-1])])
                i += 1
            kepala, isi = rows[0], [r for r in rows[1:] if not re.match(r"^:?-+:?$", r[0])]
            h = "".join(f"<th>{inline(c)}</th>" for c in kepala)
            r = "".join("<tr>" + "".join(f"<td>{inline(c)}</td>" for c in row) + "</tr>" for row in isi)
            keluar.append(f'<div class="tabel"><table><thead><tr>{h}</tr></thead><tbody>{r}</tbody></table></div>')
            teks.append(" ".join(" ".join(r) for r in rows))
            continue
        if b.startswith(">"):
            isi = []
            while i < len(baris) and baris[i].startswith(">"):
                isi.append(baris[i][1:].strip())
                i += 1
            keluar.append(f'<aside class="catatan"><p>{inline(" ".join(isi))}</p></aside>')
            teks.append(" ".join(isi))
            continue
        if re.match(r"(-|\d+\.)\s", b):
            berurut = bool(re.match(r"\d+\.", b))
            butir = []
            while i < len(baris) and (re.match(r"(-|\d+\.)\s", baris[i]) or
                                       (baris[i].startswith("  ") and butir)):
                if re.match(r"(-|\d+\.)\s", baris[i]):
                    butir.append(re.sub(r"^(-|\d+\.)\s+", "", baris[i]))
                else:
                    butir[-1] += " " + baris[i].strip()
                i += 1
            tag = "ol" if berurut else "ul"
            keluar.append(f"<{tag}>" + "".join(f"<li>{inline(x)}</li>" for x in butir) + f"</{tag}>")
            teks.extend(butir)
            continue
        if re.match(r"<[a-z]", b):
            j = i
            while j < len(baris) and baris[j].strip():
                j += 1
            keluar.append("\n".join(baris[i:j]))
            i = j
            continue
        para = []
        while i < len(baris) and baris[i].strip() and not AWAL_BLOK.match(baris[i]):
            para.append(baris[i].strip())
            i += 1
        keluar.append(f"<p>{inline(' '.join(para))}</p>")
        teks.append(" ".join(para))
    polos = re.sub(r"\s+", " ", re.sub(r"<[^>]+>", " ", " ".join(teks)))
    return "\n".join(keluar), judul, polos


def baca_md(p: Path):
    t = p.read_text(encoding="utf-8")
    meta = {}
    if t.startswith("---\n"):
        akhir = t.index("\n---\n", 4)
        for b in t[4:akhir].split("\n"):
            if ":" in b:
                k, v = b.split(":", 1)
                meta[k.strip()] = v.strip()
        t = t[akhir + 5:]
    if "judul" not in meta:
        sys.exit(f"{p}: tidak punya `judul:` di kepala berkas")
    return meta, t


def polos(t: str) -> str:
    return re.sub(r"<[^>]+>|`", "", t)


# ── kerangka halaman ────────────────────────────────────────────────────

IKON = {
    "cari": '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>',
    "tema": '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8z"/></svg>',
    "menu": '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 7h16M4 12h16M4 17h16"/></svg>',
    "wa": ('<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3.5 20.5l1.2-4.3A8.5 8.5 0 1 1 8 19.4z"/>'
           '<path d="M9 8.5c0 3.3 3 6.5 6.5 6.5l1-1.6-2-1-1 .9c-1-.4-2.2-1.6-2.6-2.6l.9-1-1-2z"/></svg>'),
    "git": ('<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M9 19c-4 1.3-4-2-6-2.5m12 4.5v-3.5c0-1 '
            '.1-1.4-.5-2 2.8-.3 5.5-1.4 5.5-6a4.6 4.6 0 0 0-1.3-3.2 4.2 4.2 0 0 0-.1-3.2s-1-.3-3.4 1.3a11.6 '
            '11.6 0 0 0-6 0C6.8 2.8 5.8 3.1 5.8 3.1a4.2 4.2 0 0 0-.1 3.2A4.6 4.6 0 0 0 4.4 9.5c0 4.6 2.7 5.7 '
            '5.5 6-.6.6-.6 1.2-.5 2V21"/></svg>'),
}


def kepala(aktif: str, naik: str) -> str:
    def tab(kunci, label, href):
        kelas = ' class="aktif" aria-current="page"' if kunci == aktif else ""
        return f'<a{kelas} href="{naik}{href}">{label}</a>'
    # Tiga garis bertingkat yang berubah jadi silang saat panel terbuka (`body.sisi-buka`), di pojok kanan atas.
    menu = (f'<button class="tombol-ikon tombol-menu" type="button" aria-label="{t("Buka navigasi")}" '
            f'aria-expanded="false" data-aksi="menu"><span></span><span></span><span></span></button>'
            ) if aktif in ("dok", "mtk") else ""
    return f"""<header class="kepala">
  <a class="merek" href="{naik}index.html" aria-label="JRG++ beranda"><img class="terang-saja" src="{naik}aset/logo.webp" alt="JRG++" width="131" height="34"><img class="gelap-saja" src="{naik}aset/logo-gelap.webp" alt="JRG++" width="131" height="34"></a>
  <nav class="situs" aria-label="{t("Situs")}">{tab("dok", t("Dokumentasi"), "web_dokumentasi/index.html")}{tab("mtk", t("Matematika × JRG"), "matematika_x_jrg/index.html")}{tab("profil", t("Profil"), "profil.html")}</nav>
  <span class="versi">v{VERSI}</span>
  <div class="kepala-kanan">
    <button class="tombol-cari" type="button" data-aksi="cari" aria-label="{t("Cari")}">{IKON["cari"]}<span>{t("Cari")}</span><kbd>/</kbd></button>
    {{BAHASA_LAIN}}
    <button class="tombol-ikon" type="button" data-aksi="tema" aria-label="{t("Ganti tema terang atau gelap")}">{IKON["tema"]}</button>
    <a class="tombol-ikon tombol-luar" href="{SALURAN_WA}" rel="noopener" aria-label="{t("Saluran WhatsApp JRG")}" title="{t("Saluran WhatsApp JRG")}">{IKON["wa"]}</a>
    <a class="tombol-ikon tombol-luar" href="{REPO}" aria-label="{t("Kode sumber di GitHub")}">{IKON["git"]}</a>
    {menu}
  </div>
</header>"""


def gaya(naik: str) -> str:
    """`situs.css` disisipkan ke tiap halaman (tanpa permintaan yang menahan tampilan); `url()`-nya ditulis ulang."""
    css = (DOCS / "aset" / "situs.css").read_text(encoding="utf-8")
    return re.sub(r'url\("([^"/:]+)"\)', lambda m: f'url("{naik}aset/{m.group(1)}")', css)


def versikan(keluar: Path):
    """Rujukan ke `aset/` di halaman diberi `?v=<sidik isinya>`, jadi pelayan boleh menyimpannya setahun."""
    sidik = {}

    def v(m):
        nama = m.group(2).lstrip("./")
        f = keluar / nama if (keluar / nama).is_file() else DOCS / nama
        if not f.is_file():
            return m.group(0)
        if f not in sidik:
            sidik[f] = hashlib.sha256(f.read_bytes()).hexdigest()[:10]
        return f"{m.group(1)}{m.group(2)}?v={sidik[f]}{m.group(3)}"

    for u in HALAMAN:
        f = keluar / (u[len(SITUS) + 1:] or "index.html")
        f = f / "index.html" if f.is_dir() else f
        isi = f.read_text(encoding="utf-8")
        f.write_text(re.sub(r'((?:src|href)="|url\(")((?:\.\./)*aset/[^"?#]+)(")', v, isi), encoding="utf-8")


def halaman(judul, deskripsi, aktif, naik, isi, skrip=(), ekstra=""):
    cari = "cari.js" if BAHASA == "en" else "cari-id.js"
    js = "".join(f'\n<script defer src="{naik}aset/{s}"></script>' for s in (cari, "situs.js") + tuple(skrip))
    return f"""<!DOCTYPE html>
<html lang="{BAHASA}">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{esc(judul)}</title>
<meta name="description" content="{esc(deskripsi)}">
<link rel="canonical" href="{{KANONIK}}">{{ALTERNATE}}
<meta property="og:type" content="website">
<meta property="og:site_name" content="JawaRustGo++ (JRG)">
<meta property="og:locale" content="{"en_US" if BAHASA == "en" else "id_ID"}">
<meta property="og:title" content="{esc(judul)}">
<meta property="og:description" content="{esc(deskripsi)}">
<meta property="og:url" content="{{KANONIK}}">
<meta name="twitter:card" content="summary_large_image">{ekstra}
<link rel="icon" type="image/png" sizes="96x96" href="{naik}aset/favicon-96.png">
<link rel="icon" type="image/png" sizes="128x128" href="{naik}aset/favicon.png">
<link rel="apple-touch-icon" href="{naik}aset/favicon.png">
<meta property="og:image" content="https://jrg-lang.org/aset/banner.jpg">
<style>{gaya(naik)}</style>
<script>try{{var t=localStorage.getItem('jrg-tema');if(t)document.documentElement.dataset.tema=t}}catch(e){{}}</script>
</head>
<body data-situs="{aktif}">
<a class="lewati" href="#isi">{t("Lewati ke isi")}</a>
{kepala(aktif, naik)}
{isi}
<div class="dialog-cari" hidden><div class="kotak-cari" role="dialog" aria-label="{t("Cari")}">
  <input type="search" placeholder="{t("Cari di dokumentasi dan kelas…")}" aria-label="{t("Kata yang dicari")}">
  <ol class="hasil-cari"></ol>
</div></div>{js}
</body>
</html>
"""


def kaki(naik: str) -> str:
    return (f'<footer class="kaki"><span class="kaki-merek"><img class="terang-saja" src="{naik}aset/logo-kaki.webp" alt="JRG++" '
            f'width="155" height="40"><img class="gelap-saja" src="{naik}aset/logo-kaki-gelap.webp" alt="JRG++" width="155" '
            f'height="40"><span>{t("versi")} {VERSI}</span></span>'
            f'<span><a href="{naik}web_dokumentasi/pasang.html">{t("Pasang")}</a> · '
            f'<a href="{naik}web_dokumentasi/rilis.html">{t("Catatan rilis")}</a> · '
            f'<a href="{naik}profil.html">{t("Profil")}</a> · '
            f'<a href="{REPO}">{t("Kode sumber")}</a> · '
            f'<a href="{SALURAN_WA}" rel="noopener">{t("Saluran WhatsApp")}</a></span></footer>')


def langkah(sebelum, sesudah, label_s=None, label_b=None):
    label_s, label_b = label_s or t("Sebelumnya"), label_b or t("Berikutnya")
    def a(x, arah, label):
        if not x:
            return "<span></span>"
        return f'<a class="ke-{arah}" href="{x[0]}"><small>{label}</small><strong>{esc(x[1])}</strong></a>'
    return (f'<nav class="langkah" aria-label="{t("Halaman berurutan")}">'
            f'{a(sebelum, "kiri", label_s)}{a(sesudah, "kanan", label_b)}</nav>')


def daftar_isi(judul):
    h2 = [j for j in judul if j[0] == 2]
    if len(h2) < 3:
        return ""
    butir = "".join(f'<li><a href="#{i}">{esc(jd)}</a></li>' for _, i, jd in h2)
    return f'<nav class="di-halaman" aria-label="{t("Di halaman ini")}"><p>{t("Di halaman ini")}</p><ol>{butir}</ol></nav>'


# ── situs dokumentasi ───────────────────────────────────────────────────

def bangun_dokumentasi(keluar: Path, cari: list):
    folder = sumber_bahasa() / "dokumentasi"
    hal = []
    for grup, nama in URUTAN_DOK:
        for n in nama:
            meta, md = baca_md(folder / f"{n}.md")
            hal.append((grup, n, meta, md))
    lebih = {p.stem for p in folder.glob("*.md")} - {h[1] for h in hal}
    if lebih:
        sys.exit(f"halaman tidak ada di URUTAN_DOK: {sorted(lebih)}")

    def menu(meta):
        return meta.get("menu", polos(meta["judul"]))

    def sidebar(aktif):
        k, grup_kini = [], None
        for grup, n, meta, _ in hal:
            if grup != grup_kini:
                if grup_kini:
                    k.append("</ul>")
                k.append(f'<p class="sisi-grup">{t(grup)}</p><ul>')
                grup_kini = grup
            kelas = ' class="aktif" aria-current="page"' if n == aktif else ""
            k.append(f'<li><a{kelas} href="{n}.html">{esc(menu(meta))}</a></li>')
        k.append("</ul>")
        return f'<aside class="sisi" aria-label="{t("Navigasi dokumentasi")}"><nav>' + "".join(k) + "</nav></aside>"

    for i, (grup, n, meta, md) in enumerate(hal):
        isi_html, judul, teks = markdown(md)
        s = hal[i - 1] if i else None
        b = hal[i + 1] if i + 1 < len(hal) else None
        nav = langkah(s and (f"{s[1]}.html", menu(s[2])), b and (f"{b[1]}.html", menu(b[2])))
        ringkas = meta.get("ringkas", "")
        badan = f"""<div class="tata">
{sidebar(n)}
<main id="isi" class="isi">
<article class="artikel">
<p class="rel">{t(grup)}</p>
<h1>{inline(meta["judul"])}</h1>
{f'<p class="ringkas">{inline(ringkas)}</p>' if ringkas else ''}
{isi_html}
</article>
{nav}
{kaki("../")}
</main>
{daftar_isi(judul)}
</div>"""
        jdl = t("Dokumentasi JawaRustGo++ (JRG)") if n == "index" else f'{polos(meta["judul"])} — {t("Dokumentasi JRG")}'
        tulis(keluar / "web_dokumentasi" / f"{n}.html",
              halaman(jdl, polos(ringkas or meta["judul"]), "dok", "../", badan))
        cari.append({"j": polos(meta["judul"]), "u": f"web_dokumentasi/{n}.html", "g": t("Dokumentasi"),
                     "k": polos(ringkas), "t": teks[:1500]})
        for lv, hid, jd in judul:
            if lv == 2:
                cari.append({"j": jd, "u": f"web_dokumentasi/{n}.html#{hid}", "g": menu(meta), "k": "", "t": ""})
    return len(hal)


# ── situs matematika ────────────────────────────────────────────────────

LABEL_CATATAN = {"tip": "Tips", "info": "Catatan", "warn": "Hati-hati", "bug": "Jebakan",
                 "fun": "Tahukah kamu", "real": "Di dunia nyata"}


def blok_mtk(b, bab_id, nomor_kuis):
    tb = b.get("type")
    if tb == "heading":
        lencana = {"konsep": t("Konsep"), "kode": t("Kode JRG")}.get(b.get("badge"), b.get("badge") or "")
        lab = f'<span class="lencana">{esc(str(lencana))}</span>' if lencana else ""
        teks = b.get("text", "")
        return f'<h2 id="{slug(teks)}">{lab}{teks}</h2>', teks
    if tb == "reftitle":
        return f'<h3>{b.get("text", "")}</h3>', b.get("text", "")
    if tb == "paragraph":
        return f'<p>{b.get("html", "")}</p>', b.get("html", "")
    if tb == "keypoint":
        jenis = b.get("subtype") or "info"
        jdl = b.get("title") or t(LABEL_CATATAN.get(jenis, "Catatan"))
        return (f'<aside class="catatan catatan-{jenis}"><p class="catatan-judul">{jdl}</p>'
                f'<div>{b.get("html", "")}</div></aside>'), b.get("html", "")
    if tb == "code":
        kode = b.get("code", "")
        return blok_kode(kode, "jrg", b.get("filename", ""), b.get("output") or None, jalan=True), kode
    if tb == "mathbox":
        baris = "".join(f'<div class="rumus-{"persamaan" if l.get("kind") == "eq" else "langkah"}">{l.get("html", "")}</div>'
                        for l in b.get("lines", []))
        return f'<div class="rumus">{baris}</div>', ""
    if tb == "table":
        h = "".join(f"<th>{x}</th>" for x in b.get("headers", []))
        r = "".join("<tr>" + "".join(f"<td>{c}</td>" for c in row) + "</tr>" for row in b.get("rows", []))
        return f'<div class="tabel"><table><thead><tr>{h}</tr></thead><tbody>{r}</tbody></table></div>', ""
    if tb == "shapelist":
        k = "".join(f'<div class="bentuk"><b>{x.get("name", "")}</b><span>{x.get("formula", "")}</span></div>'
                    for x in b.get("items", []))
        return f'<div class="daftar-bentuk">{k}</div>', ""
    if tb == "pctbar":
        p = b.get("percent", 50)
        return (f'<div class="batang-persen"><div style="width:{p}%"></div>'
                f'<span>{b.get("label", "")}</span></div>'), ""
    if tb == "practice":
        return (f'<details class="latihan"><summary>{t("Latihan mandiri")}</summary>'
                f'<div>{b.get("html", "")}</div></details>'), ""
    if tb == "quiz":
        nomor_kuis[0] += 1
        qid = b.get("qid") or f"{bab_id}-{nomor_kuis[0]}"
        pil = "".join(
            f'<button type="button" data-benar="{1 if o.get("correct") else 0}">'
            f'<span>{"ABCDEF"[i]}</span>{o.get("text", "")}</button>'
            for i, o in enumerate(b.get("options", [])))
        return (f'<div class="kuis" data-kuis="{esc(qid)}"><p class="kuis-label">{t("Kuis")} {nomor_kuis[0]}</p>'
                f'<p class="kuis-tanya">{b.get("question", "")}</p><div class="kuis-pilihan">{pil}</div>'
                f'<p class="kuis-umpan benar" hidden>{b.get("feedbackOk", "")}</p>'
                f'<p class="kuis-umpan salah" hidden>{b.get("feedbackNo", "")}</p></div>'), b.get("question", "")
    if tb == "raw":
        return f'<div class="mentah">{b.get("html", "")}</div>', ""
    sys.exit(f"jenis blok matematika tidak dikenal: {tb} (bab {bab_id})")


def bangun_matematika(keluar: Path, cari: list):
    data = json.loads((sumber_bahasa() / "matematika.json").read_text(encoding="utf-8"))
    bab = data["content"]
    pertama = bab[0]["id"]
    berkas = {c["id"]: ("index" if c["id"] == pertama else c["id"]) + ".html" for c in bab}
    per_id = {c["id"]: c for c in bab}
    grup_dari = {i: g["label"] for g in data["navGroups"] for i in g["items"]}
    dilacak = [c["id"] for c in bab if c.get("kind") in ("chapter", "project")]

    def label(c):
        return c.get("navLabel") or c.get("title", c["id"])

    soal = {}
    for c in bab:
        q = [b.get("qid") or f'{c["id"]}-{n}'
             for n, b in enumerate((b for b in c.get("blocks", []) if b.get("type") == "quiz"), 1)]
        soal[c["id"]] = q

    def sidebar(aktif):
        k = [f'<div class="progres"><div class="progres-batang"><div></div></div>'
             f'<p><span class="progres-angka">0</span> {t("dari")} {len(dilacak)} {t("bab selesai")}</p></div>']
        for g in data["navGroups"]:
            k.append(f'<p class="sisi-grup">{esc(g["label"])}</p><ul>')
            for i in g["items"]:
                kelas = ' class="aktif" aria-current="page"' if i == aktif else ""
                k.append(f'<li><a{kelas} href="{berkas[i]}" data-bab="{i}">{esc(label(per_id[i]))}</a></li>')
            k.append("</ul>")
        return f'<aside class="sisi" aria-label="{t("Daftar bab")}"><nav>' + "".join(k) + "</nav></aside>"

    for idx, c in enumerate(bab):
        nomor = [0]
        bagian, teks = [], []
        for b in c.get("blocks", []):
            h, tk = blok_mtk(b, c["id"], nomor)
            bagian.append(h)
            teks.append(re.sub(r"<[^>]+>", " ", tk))
        s = bab[idx - 1] if idx else None
        n = bab[idx + 1] if idx + 1 < len(bab) else None
        nav = langkah(s and (berkas[s["id"]], s["title"]), n and (berkas[n["id"]], n["title"]),
                      t("Bab sebelumnya"), t("Bab berikutnya"))
        rel = esc(grup_dari.get(c["id"], ""))
        lab = label(c).split(" — ")[0]
        if lab != c.get("title") and lab != grup_dari.get(c["id"]):
            rel = f"{esc(lab)} · {rel}" if rel else esc(lab)
        sub = c.get("subtitle")
        pembuka = (sumber_bahasa() / "kelas-pembuka.html").read_text(encoding="utf-8") if idx == 0 else ""
        tombol = ""
        if c.get("kind") == "project":
            tombol = (f'<p class="selesai-proyek"><button class="tombol" type="button" '
                      f'data-proyek="{c["id"]}">{t("Tandai proyek selesai")}</button></p>')
        badan = f"""<div class="tata">
{sidebar(c["id"])}
<main id="isi" class="isi">
<article class="artikel kelas" data-bab="{c["id"]}">
<p class="rel">{rel}</p>
<h1>{esc(c.get("title", ""))}</h1>
{f'<p class="ringkas">{sub}</p>' if sub else ''}
{pembuka}
{chr(10).join(bagian)}
{tombol}
</article>
{nav}
{kaki("../")}
</main>
</div>"""
        jdl = t("Matematika × JRG — belajar dari nol") if idx == 0 else f'{c.get("title")} — {t("Matematika × JRG")}'
        desk = re.sub(r"<[^>]+>", "", sub or c.get("title", ""))[:180]
        tulis(keluar / "matematika_x_jrg" / berkas[c["id"]],
              halaman(jdl, desk, "mtk", "../", badan, ("kelas-data.js", "kelas.js")))
        cari.append({"j": c.get("title", ""), "u": f"matematika_x_jrg/{berkas[c['id']]}", "g": t("Matematika × JRG"),
                     "k": re.sub(r"<[^>]+>", "", sub or ""),
                     "t": re.sub(r"\s+", " ", " ".join(teks))[:1500]})
    tulis(KELUAR / "aset" / "kelas-data.js",
          "// Dibangun perkakas/bangun_situs.py.\nwindow.JRG_KELAS = "
          + json.dumps({"bab": dilacak, "soal": {i: soal[i] for i in dilacak},
                        "proyek": [c["id"] for c in bab if c.get("kind") == "project"]},
                       ensure_ascii=False) + ";\n")
    return len(bab)


# ── beranda ─────────────────────────────────────────────────────────────

def bangun_beranda(keluar: Path):
    isi = (sumber_bahasa() / "beranda.html").read_text(encoding="utf-8")
    isi = isi.replace("{VERSI}", VERSI).replace("{REPO}", REPO)
    isi = re.sub(r"^```.*?^```$(?:\s*^```keluaran.*?^```$)?", lambda m: markdown(m.group(0))[0],
                 isi, flags=re.S | re.M)
    badan = f'<main id="isi" class="beranda">\n{isi}\n{kaki("")}\n</main>'
    judul, desk = (("JawaRustGo++ (JRG) — a programming language",
                    "JawaRustGo++ (JRG): a programming language with four execution engines (a fifth, WebAssembly, "
                    "is being built), diagnostics that teach, and a math course from zero.")
                   if BAHASA == "en" else
                   ("JawaRustGo++ (JRG) — bahasa pemrograman",
                    "JawaRustGo++ (JRG): bahasa pemrograman dengan pesan galat berbahasa Indonesia, "
                    "empat mesin eksekusi (mesin kelima, WebAssembly, sedang dibuat), dan kelas matematika dari nol."))
    tulis(keluar / "index.html", halaman(judul, desk, "beranda", "", badan, ekstra=data_terstruktur()))


def data_terstruktur() -> str:
    """JSON-LD beranda: nama situs dan bahasanya, supaya mesin pencari mengenali "JRG" sebagai namanya."""
    data = [
        {"@context": "https://schema.org", "@type": "WebSite", "name": "JawaRustGo++",
         "alternateName": ["JRG", "JawaRustGo++ (JRG)", "bahasa pemrograman JRG"], "url": f"{SITUS}/",
         "inLanguage": BAHASA},
        {"@context": "https://schema.org", "@type": "ComputerLanguage", "name": "JawaRustGo++",
         "alternateName": "JRG", "url": f"{SITUS}/", "sameAs": [REPO, SALURAN_WA],
         "creator": {"@type": "Person", "name": "Muhamad Surya Widianto", "url": f"{SITUS}/profil.html",
                     "sameAs": ["https://github.com/Kodok-Kejepit", "https://freease.cloud",
                                "https://www.linkedin.com/in/muhamad-surya-widianto-3567ab40a"]}},
    ]
    return "".join(f'\n<script type="application/ld+json">{json.dumps(d, ensure_ascii=False)}</script>'
                   for d in data)


def bangun_profil(keluar: Path, cari: list):
    isi = (sumber_bahasa() / "profil.html").read_text(encoding="utf-8").replace("{REPO}", REPO)
    badan = f'<main id="isi" class="profil">\n{isi}\n{kaki("")}\n</main>'
    en = BAHASA == "en"
    tulis(keluar / "profil.html", halaman(
        "Muhamad Surya Widianto — " + ("creator of JawaRustGo++" if en else "pembuat JawaRustGo++"),
        ("Profile of Muhamad Surya Widianto, creator of the JawaRustGo++ (JRG) programming language." if en else
         "Profil Muhamad Surya Widianto, pembuat bahasa pemrograman JawaRustGo++ (JRG)."),
        "profil", "", badan))
    cari.append({"j": t("Profil pembuat"), "u": "profil.html", "g": t("Profil"),
                 "k": "Muhamad Surya Widianto, " + ("creator of JawaRustGo++" if en else "pembuat JawaRustGo++"),
                 "t": re.sub(r"<[^>]+>", " ", isi)[:800]})


# Halaman di domain yang sama tapi dibangun di luar skrip ini (folder sendiri di server).
HALAMAN_LUAR = [f"{SITUS}/aethvirse/"]
PETA_LUAR = [f"{SITUS}/aethvirse/sitemap.xml"]


def peta_situs(keluar: Path):
    """`sitemap.xml` dari halaman yang benar-benar ditulis, dan `robots.txt` yang menunjuknya."""
    baris = "".join(f"  <url><loc>{esc(u)}</loc></url>\n" for u in sorted(set(HALAMAN + HALAMAN_LUAR)))
    tulis(keluar / "sitemap.xml", '<?xml version="1.0" encoding="UTF-8"?>\n'
          '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n' + baris + "</urlset>\n")
    peta = "".join(f"Sitemap: {u}\n" for u in [f"{SITUS}/sitemap.xml"] + PETA_LUAR)
    tulis(keluar / "robots.txt", f"User-agent: *\nAllow: /\n\n{peta}")


def pohon_id(keluar: Path):
    """Halaman `/id/` merujuk aset yang ada di akar: satu `../` lagi."""
    for f in (keluar / "id").rglob("*.html"):
        isi = f.read_text(encoding="utf-8")
        isi = re.sub(r'((?:src|href)="|url\(")((?:\.\./)*)(aset/)', r"\1../\2\3", isi)
        f.write_text(isi, encoding="utf-8")


def main():
    global KELUAR, BAHASA
    keluar = DOCS
    if "--keluar" in sys.argv:
        keluar = Path(sys.argv[sys.argv.index("--keluar") + 1]).resolve()
    KELUAR = keluar
    cari_en, cari_id = [], []
    BAHASA = "en"
    n_dok = bangun_dokumentasi(keluar, cari_en)
    bangun_beranda(keluar)
    bangun_profil(keluar, cari_en)
    n_mtk = bangun_matematika(keluar, cari_en)
    BAHASA = "id"
    bangun_matematika(keluar / "id", cari_id)
    bangun_dokumentasi(keluar / "id", cari_id)
    bangun_beranda(keluar / "id")
    bangun_profil(keluar / "id", cari_id)
    pohon_id(keluar)
    for nama, cari, awalan in (("cari.js", cari_en, ""), ("cari-id.js", cari_id, "id/")):
        isi = [dict(c, u=awalan + c["u"]) for c in cari]
        tulis(keluar / "aset" / nama,
              "// Dibangun perkakas/bangun_situs.py.\nwindow.JRG_CARI = " + json.dumps(isi, ensure_ascii=False) + ";\n")
    peta_situs(keluar)
    versikan(keluar)
    print(f"dokumentasi {n_dok} halaman x 2 bahasa, matematika {n_mtk} halaman, {len(cari_en)}+{len(cari_id)} entri cari")


if __name__ == "__main__":
    main()
