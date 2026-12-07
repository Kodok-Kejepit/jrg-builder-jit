// src/arsip_inti.rs — sisi BACA `zip::` dan `tar::` (daftar, isi satu entri) atas `NilaiK`, tanpa `std`.
// SALINAN PERSISNYA di `runtime/src/arsip_inti.rs`, dijaga tes. Berkasnya dibaca lewat `Baca`; `extract`/`create`
// (yang menulis) tetap milik `jrgc`, tapi memeriksa arsip dengan daftar yang sama dari sini.
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use crate::jalur_inti::alasan_jalur;
use crate::nilai_k::{larik_byte, Keluar, NilaiK};

/// Nama yang dilayani inti ini, untuk jembatan mini dan codegen.
pub const NAMA: &[&str] = &["zip::list", "zip::read", "zip::read_text", "tar::list", "tar::read", "tar::read_text"];

/// Batas arsip yang dibaca: jumlah entri, total isi terbongkar, dan isi satu entri di memori.
pub const MAKS_ENTRI: usize = 65_535;
pub const MAKS_TOTAL: u64 = 1 << 30;
pub const MAKS_SATU: u64 = 256 << 20;

/// Berkas arsip utuh; `Err` berisi kalimat `host::galat_io`.
pub trait Baca {
    fn baca(&self, jalur: &str) -> Result<Vec<u8>, String>;
}

/// Nama di dalam arsip yang aman jadi jalur relatif: tanpa `..`, jalur absolut, `\`, huruf drive, NUL
/// atau bagian kosong. Ini satu-satunya penjaga zip-slip, dipakai saat membaca DAN membuat arsip.
pub fn periksa_nama(nama: &str) -> Result<(), String> {
    match alasan_jalur(nama) {
        Some(a) if a.contains("`..`") => Err(format!("nama `{}` di arsip ditolak: {} (zip-slip)", nama.escape_debug(), a)),
        Some(a) => Err(format!("nama `{}` di arsip ditolak: {}", nama.escape_debug(), a)),
        None => Ok(()),
    }
}

/// Nama yang jadi jalur sama (huruf besar-kecil tidak dibedakan, seperti sebagian sistem berkas), atau berkas
/// yang juga dipakai sebagai folder (`a` dan `a/b`), ditolak sebelum apa pun dibongkar atau ditulis.
pub fn periksa_tabrakan<'a>(nama: impl Iterator<Item = &'a str>) -> Result<(), String> {
    let mut ada: BTreeMap<String, bool> = BTreeMap::new();
    let semua: Vec<&str> = nama.collect();
    for n in &semua {
        let folder = n.ends_with('/');
        if ada.insert(n.trim_end_matches('/').to_lowercase(), folder).is_some() {
            return Err(format!("nama `{}` muncul dua kali (huruf besar-kecil tidak dibedakan)", n));
        }
    }
    for n in &semua {
        let inti = n.trim_end_matches('/').to_lowercase();
        let mut induk = inti.as_str();
        while let Some((i, _)) = induk.rsplit_once('/') {
            if ada.get(i) == Some(&false) { return Err(format!("`{}` dipakai sebagai berkas dan juga folder", i)); }
            induk = i;
        }
    }
    Ok(())
}

// ── ZIP ──

const SIG_LOKAL: u32 = 0x0403_4b50;
const SIG_PUSAT: u32 = 0x0201_4b50;
const SIG_AKHIR: u32 = 0x0605_4b50;

/// Satu entri dari direktori pusat, sudah diperiksa.
pub struct EntriZip {
    pub nama: String,
    pub folder: bool,
    pub metode: u16,
    pub crc: u32,
    pub mampat: u64,
    pub ukuran: u64,
    pub data: usize,
    /// Bit eksekusi, cuma dipasang di sistem unix saat membongkar.
    pub exe: bool,
}

fn u16_di(b: &[u8], i: usize) -> Option<u16> { b.get(i..i + 2).map(|s| u16::from_le_bytes([s[0], s[1]])) }
fn u32_di(b: &[u8], i: usize) -> Option<u32> { b.get(i..i + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])) }

/// Baca dan periksa seluruh direktori pusat. Tidak ada byte yang dibongkar di sini.
pub fn zip_daftar(b: &[u8]) -> Result<Vec<EntriZip>, String> {
    // Akhir direktori pusat: yang TERAKHIR yang komentarnya pas sampai ujung berkas.
    let mulai = b.len().saturating_sub(22 + 65_535);
    let akhir = (mulai..=b.len().saturating_sub(22)).rev()
        .find(|&i| u32_di(b, i) == Some(SIG_AKHIR) && u16_di(b, i + 20).map(|k| i + 22 + k as usize) == Some(b.len()))
        .ok_or("bukan arsip ZIP: penanda akhir direktori pusat tidak ada")?;
    let (disk, disk_pusat) = (u16_di(b, akhir + 4).unwrap(), u16_di(b, akhir + 6).unwrap());
    let (n_disk, n) = (u16_di(b, akhir + 8).unwrap(), u16_di(b, akhir + 10).unwrap() as usize);
    let (ukuran_pusat, awal_pusat) = (u32_di(b, akhir + 12).unwrap() as usize, u32_di(b, akhir + 16).unwrap() as usize);
    if disk != 0 || disk_pusat != 0 || n_disk as usize != n {
        return Err("arsip ZIP berjilid banyak tidak didukung".into());
    }
    if n == 0xFFFF || awal_pusat == 0xFFFF_FFFF || ukuran_pusat == 0xFFFF_FFFF {
        return Err("arsip ZIP64 (di atas 65 535 entri atau 4 GiB) tidak didukung".into());
    }
    if awal_pusat.checked_add(ukuran_pusat) != Some(akhir) {
        return Err("direktori pusat tidak berakhir tepat di penanda akhirnya — arsipnya rusak, \
                    atau ada data yang disisipkan di depannya".into());
    }
    if n > MAKS_ENTRI { return Err(format!("arsip berisi {} entri, batasnya {}", n, MAKS_ENTRI)); }
    let mut hasil = Vec::with_capacity(n);
    let mut total = 0u64;
    let mut p = awal_pusat;
    for _ in 0..n {
        if u32_di(b, p) != Some(SIG_PUSAT) { return Err("entri direktori pusat rusak".into()); }
        let dibuat = u16_di(b, p + 4).ok_or("entri terpotong")?;
        let flag = u16_di(b, p + 8).ok_or("entri terpotong")?;
        let metode = u16_di(b, p + 10).ok_or("entri terpotong")?;
        let crc = u32_di(b, p + 16).ok_or("entri terpotong")?;
        let mampat = u32_di(b, p + 20).ok_or("entri terpotong")? as u64;
        let ukuran = u32_di(b, p + 24).ok_or("entri terpotong")? as u64;
        let (ln, le, lk) = (u16_di(b, p + 28).ok_or("entri terpotong")? as usize,
                            u16_di(b, p + 30).ok_or("entri terpotong")? as usize,
                            u16_di(b, p + 32).ok_or("entri terpotong")? as usize);
        let atribut = u32_di(b, p + 38).ok_or("entri terpotong")?;
        let lokal = u32_di(b, p + 42).ok_or("entri terpotong")? as usize;
        let mentah = b.get(p + 46..p + 46 + ln).ok_or("nama entri melewati akhir arsip")?;
        p += 46 + ln + le + lk;
        if p > akhir { return Err("direktori pusat melewati batasnya".into()); }
        let nama = core::str::from_utf8(mentah).map_err(|_| {
            "nama entri bukan UTF-8 — arsip ini memakai pengodean lama yang tidak bisa dibaca pasti".to_string()
        })?.to_string();
        periksa_nama(&nama)?;
        if flag & 1 != 0 { return Err(format!("`{}` terenkripsi — arsip bersandi tidak didukung", nama)); }
        if metode != 0 && metode != 8 {
            return Err(format!("`{}` dimampatkan dengan metode {} — yang didukung cuma simpan (0) dan deflate (8)", nama, metode));
        }
        if mampat == 0xFFFF_FFFF || ukuran == 0xFFFF_FFFF || lokal == 0xFFFF_FFFF {
            return Err(format!("`{}` memakai ukuran ZIP64 — tidak didukung", nama));
        }
        // Atribut Unix (dibuat di Unix): cuma berkas biasa dan folder; tautan simbolik ditolak.
        let mode = if dibuat >> 8 == 3 { atribut >> 16 } else { 0 };
        let jenis = mode & 0o170_000;
        let folder = nama.ends_with('/');
        if jenis == 0o120_000 { return Err(format!("`{}` adalah tautan simbolik — ditolak, ia bisa menunjuk ke luar folder tujuan", nama)); }
        if jenis != 0 && jenis != 0o100_000 && jenis != 0o040_000 {
            return Err(format!("`{}` bukan berkas biasa atau folder", nama));
        }
        if folder && ukuran != 0 { return Err(format!("folder `{}` punya isi", nama)); }
        // Header lokal harus menyebut nama yang sama: pembaca lain memakai yang itu.
        if u32_di(b, lokal) != Some(SIG_LOKAL) { return Err(format!("header lokal `{}` rusak", nama)); }
        let (lnl, lel) = (u16_di(b, lokal + 26).ok_or("header lokal terpotong")? as usize,
                          u16_di(b, lokal + 28).ok_or("header lokal terpotong")? as usize);
        if b.get(lokal + 30..lokal + 30 + lnl) != Some(mentah) {
            return Err(format!("nama `{}` di direktori pusat berbeda dengan di header lokalnya — dua pembaca \
                                bisa melihat dua arsip berbeda", nama));
        }
        let data = lokal + 30 + lnl + lel;
        if (data as u64).checked_add(mampat).map_or(true, |x| x > awal_pusat as u64) {
            return Err(format!("isi `{}` melewati awal direktori pusat", nama));
        }
        total = total.saturating_add(ukuran);
        if total > MAKS_TOTAL {
            return Err(format!("isi arsip terbongkar lebih dari {} MiB — dianggap bom zip", MAKS_TOTAL >> 20));
        }
        hasil.push(EntriZip { nama, folder, metode, crc, mampat, ukuran, data, exe: mode & 0o111 != 0 });
    }
    if p != akhir { return Err("direktori pusat berisi lebih dari jumlah entri yang dinyatakan".into()); }
    periksa_tabrakan(hasil.iter().map(|e| e.nama.as_str()))?;
    // Isi dua entri tidak boleh berbagi byte: begitulah bom zip bertumpuk dibuat.
    let mut rentang: Vec<(usize, u64)> = hasil.iter().map(|e| (e.data, e.data as u64 + e.mampat)).collect();
    rentang.sort();
    if rentang.windows(2).any(|w| (w[1].0 as u64) < w[0].1) {
        return Err("isi dua entri saling tumpang-tindih — dianggap bom zip".into());
    }
    Ok(hasil)
}

/// Isi satu entri, dibongkar dan diperiksa ukuran serta CRC-nya.
pub fn zip_isi(b: &[u8], e: &EntriZip) -> Result<Vec<u8>, String> {
    let mentah = &b[e.data..e.data + e.mampat as usize];
    let isi = match e.metode {
        0 => mentah.to_vec(),
        _ => crate::kompres::inflate(mentah, e.ukuran as usize)
            .map_err(|g| format!("`{}`: {}", e.nama, g))?,
    };
    if isi.len() as u64 != e.ukuran {
        return Err(format!("`{}`: isinya {} byte, arsipnya menyatakan {}", e.nama, isi.len(), e.ukuran));
    }
    if crate::kompres::crc32(&isi) != e.crc {
        return Err(format!("`{}`: CRC tidak cocok — arsipnya rusak", e.nama));
    }
    Ok(isi)
}

// ── TAR ──

/// Kepala pax dan nama panjang GNU paling besar — isinya cuma nama dan beberapa angka.
const MAKS_META: u64 = 1 << 20;
pub const BLOK: usize = 512;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Jenis { Berkas, Folder, Symlink, Hardlink, Perangkat, Fifo }

impl Jenis {
    pub fn kata(self) -> &'static str {
        match self {
            Jenis::Berkas => "berkas", Jenis::Folder => "folder", Jenis::Symlink => "symlink",
            Jenis::Hardlink => "hardlink", Jenis::Perangkat => "perangkat", Jenis::Fifo => "fifo",
        }
    }
}

/// Satu entri yang sudah diperiksa; `data` adalah posisi isinya di arsip (tanpa gzip).
#[derive(Debug)]
pub struct EntriTar {
    pub nama: String,
    pub jenis: Jenis,
    pub tautan: String,
    pub ukuran: u64,
    pub data: usize,
    pub exe: bool,
}

/// Angka kepala: oktal berakhiran spasi/NUL, atau base-256 GNU (bit tinggi); selain itu ditolak, bukan dibaca 0.
fn angka(f: &[u8], apa: &str) -> Result<u64, String> {
    let salah = || format!("{} di kepala tar bukan angka yang sah", apa);
    if f[0] & 0x80 != 0 {
        if f[0] & 0x40 != 0 { return Err(format!("{} di kepala tar negatif", apa)); }
        let mut v = (f[0] & 0x3f) as u64;
        for &b in &f[1..] { v = v.checked_mul(256).and_then(|v| v.checked_add(b as u64)).ok_or_else(salah)?; }
        return Ok(v);
    }
    let mut i = 0;
    while i < f.len() && f[i] == b' ' { i += 1; }
    let mut v: u64 = 0;
    while i < f.len() && (b'0'..=b'7').contains(&f[i]) {
        v = v.checked_mul(8).and_then(|v| v.checked_add((f[i] - b'0') as u64)).ok_or_else(salah)?;
        i += 1;
    }
    if f[i..].iter().any(|&b| b != b' ' && b != 0) { return Err(salah()); }
    Ok(v)
}

fn teks_c(f: &[u8], apa: &str) -> Result<String, String> {
    let n = f.iter().position(|&b| b == 0).unwrap_or(f.len());
    String::from_utf8(f[..n].to_vec()).map_err(|_| format!("{} di kepala tar bukan UTF-8", apa))
}

/// Rekaman pax `"<panjang> <kunci>=<nilai>\n"`; panjangnya harus tepat, kunci kembar ditolak.
fn urai_pax(d: &[u8]) -> Result<BTreeMap<String, String>, String> {
    let mut m = BTreeMap::new();
    let mut p = 0;
    while p < d.len() {
        let sp = d[p..].iter().position(|&b| b == b' ').ok_or("rekaman pax tanpa panjang")?;
        let pj: usize = core::str::from_utf8(&d[p..p + sp]).ok().filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
            .and_then(|s| s.parse().ok()).ok_or("panjang rekaman pax bukan angka")?;
        if pj <= sp + 1 || p + pj > d.len() || d[p + pj - 1] != b'\n' {
            return Err("panjang rekaman pax tidak cocok dengan isinya".into());
        }
        let isi = core::str::from_utf8(&d[p + sp + 1..p + pj - 1]).map_err(|_| "rekaman pax bukan UTF-8")?;
        let (k, v) = isi.split_once('=').ok_or("rekaman pax tanpa `=`")?;
        if k.is_empty() { return Err("rekaman pax berkunci kosong".into()); }
        if m.insert(k.to_string(), v.to_string()).is_some() {
            return Err(format!("kunci pax `{}` muncul dua kali — pembaca lain bisa memilih yang lain", k));
        }
        p += pj;
    }
    Ok(m)
}

/// `.tar.gz` dibongkar dulu (batas bom yang sama); format mampat lain disebut, bukan dibaca sebagai tar rusak.
pub fn buka_mampat(b: Vec<u8>) -> Result<Vec<u8>, String> {
    if b.starts_with(&[0x1f, 0x8b]) {
        return crate::gzip_inti::bongkar(&b, MAKS_TOTAL as usize + (64 << 20)).map_err(|e| {
            if e.contains("melewati batas") { format!("isi gzip-nya lebih dari {} MiB — dianggap bom", MAKS_TOTAL >> 20) }
            else { format!("lapisan gzip: {}", e) }
        });
    }
    for (sidik, apa) in [(&b"BZh"[..], "bzip2"), (&[0xfd, b'7', b'z', b'X', b'Z', 0][..], "xz"), (&[0x28, 0xb5, 0x2f, 0xfd][..], "zstd")] {
        if b.starts_with(sidik) { return Err(format!("dimampatkan dengan {} — yang didukung cuma tar polos dan gzip", apa)); }
    }
    Ok(b)
}

/// Baca dan periksa seluruh arsip. Tidak ada yang ditulis di sini, dan tidak ada entri yang dibuang diam-diam.
pub fn tar_daftar(b: &[u8]) -> Result<Vec<EntriTar>, String> {
    let mut hasil: Vec<EntriTar> = Vec::new();
    let (mut p, mut total) = (0usize, 0u64);
    let mut pax: Option<BTreeMap<String, String>> = None;
    let (mut nama_gnu, mut tautan_gnu): (Option<String>, Option<String>) = (None, None);
    loop {
        if p == b.len() { return Err("arsip berakhir tanpa penanda akhir (dua blok nol) — terpotong?".into()); }
        if p + BLOK > b.len() { return Err("kepala tar terpotong".into()); }
        let h = &b[p..p + BLOK];
        if h.iter().all(|&x| x == 0) {
            if pax.is_some() || nama_gnu.is_some() || tautan_gnu.is_some() {
                return Err("kepala pax atau nama panjang tanpa entri sesudahnya".into());
            }
            // Sesudah penanda akhir cuma boleh ada nol (pengisi rekaman); data lain ditolak, bukan dibuang.
            if b[p..].iter().any(|&x| x != 0) {
                return Err(format!("ada data sesudah penanda akhir arsip (byte ke-{}) — ditolak, bukan dibuang diam-diam",
                                   p + b[p..].iter().position(|&x| x != 0).unwrap()));
            }
            break;
        }
        let ke = hasil.len() + 1;
        let cek = angka(&h[148..156], "checksum")?;
        let tak_bertanda: u64 = h.iter().enumerate().map(|(i, &x)| if (148..156).contains(&i) { 32 } else { x as u64 }).sum();
        let bertanda: i64 = h.iter().enumerate().map(|(i, &x)| if (148..156).contains(&i) { 32 } else { x as i8 as i64 }).sum();
        if cek != tak_bertanda && cek as i64 != bertanda {
            return Err(if p == 0 { "bukan arsip tar (checksum kepala pertama tidak cocok)".into() }
                       else { format!("checksum kepala entri ke-{} tidak cocok — arsipnya rusak", ke) });
        }
        let posix = &h[257..263] == b"ustar\0";
        let gnu = &h[257..265] == b"ustar  \0";
        if !posix && !gnu && h[257..265].iter().any(|&x| x != 0) {
            return Err(format!("penanda format kepala entri ke-{} tidak dikenal", ke));
        }
        let jenis_b = h[156];
        let mut ukuran = angka(&h[124..136], "ukuran")?;
        let awal = p + BLOK;
        let isi_akhir = |u: u64| -> Result<usize, String> {
            let u = usize::try_from(u).map_err(|_| "ukuran entri terlalu besar".to_string())?;
            awal.checked_add(u).filter(|&a| a <= b.len()).ok_or_else(|| format!("isi entri ke-{} terpotong", ke))
        };
        if matches!(jenis_b, b'x' | b'g' | b'L' | b'K') {
            if ukuran > MAKS_META { return Err(format!("kepala tambahan berukuran {} byte — dianggap serangan", ukuran)); }
            let akhir = isi_akhir(ukuran)?;
            let d = &b[awal..akhir];
            match jenis_b {
                b'x' => {
                    if pax.is_some() { return Err("dua kepala pax berturut-turut untuk satu entri".into()); }
                    pax = Some(urai_pax(d)?);
                }
                b'g' => {
                    let g = urai_pax(d)?;
                    if let Some(k) = g.keys().find(|k| matches!(k.as_str(), "path" | "linkpath" | "size") || k.starts_with("GNU.sparse")) {
                        return Err(format!("kepala pax global memuat `{}` — berlaku untuk semua entri, ditolak", k));
                    }
                }
                _ => {
                    let slot = if jenis_b == b'L' { &mut nama_gnu } else { &mut tautan_gnu };
                    if slot.is_some() { return Err("dua nama panjang GNU berturut-turut untuk satu entri".into()); }
                    *slot = Some(teks_c(d, "nama panjang GNU")?);
                }
            }
            p = awal + (akhir - awal).div_ceil(BLOK) * BLOK;
            continue;
        }
        let jenis = match jenis_b {
            b'0' | 0 | b'7' => Jenis::Berkas,
            b'5' => Jenis::Folder,
            b'2' => Jenis::Symlink,
            b'1' => Jenis::Hardlink,
            b'3' | b'4' => Jenis::Perangkat,
            b'6' => Jenis::Fifo,
            b'S' => return Err(format!("entri ke-{} berkas sparse GNU — tidak didukung, isinya akan terbaca salah", ke)),
            lain => return Err(format!("jenis entri `{}` di entri ke-{} tidak didukung", (lain as char).escape_default(), ke)),
        };
        let px = pax.take().unwrap_or_default();
        if let Some(k) = px.keys().find(|k| k.starts_with("GNU.sparse")) {
            return Err(format!("entri ke-{} memuat `{}` (sparse) — tidak didukung, isinya akan terbaca salah", ke, k));
        }
        // Ukuran pax menang, tapi dua ukuran BERBEDA untuk satu entri adalah dua arsip (kelas CVE-2025-62518).
        if let Some(s) = px.get("size") {
            let n: u64 = s.parse().ok().filter(|_| s.bytes().all(|c| c.is_ascii_digit())).ok_or("ukuran pax bukan angka")?;
            if ukuran != 0 && ukuran != n {
                return Err(format!("entri ke-{} punya dua ukuran ({} di kepala ustar, {} di pax) — pembaca lain bisa \
                                    membaca arsip yang berbeda", ke, ukuran, n));
            }
            ukuran = n;
        }
        let mut nama = match (px.get("path"), nama_gnu.take()) {
            (Some(_), Some(_)) => return Err(format!("entri ke-{} punya nama pax dan nama panjang GNU sekaligus", ke)),
            (Some(n), None) => n.clone(),
            (None, Some(n)) => n,
            (None, None) => {
                let n = teks_c(&h[0..100], "nama")?;
                let awalan = if posix { teks_c(&h[345..500], "awalan nama")? } else { String::new() };
                if awalan.is_empty() { n } else { format!("{}/{}", awalan, n) }
            }
        };
        let tautan = match (px.get("linkpath"), tautan_gnu.take()) {
            (Some(_), Some(_)) => return Err(format!("entri ke-{} punya tujuan tautan pax dan GNU sekaligus", ke)),
            (Some(t), None) => t.clone(),
            (None, Some(t)) => t,
            (None, None) => teks_c(&h[157..257], "tujuan tautan")?,
        };
        let mode = angka(&h[100..108], "mode")?;
        let akhir = isi_akhir(ukuran)?;
        p = awal + (akhir - awal).div_ceil(BLOK) * BLOK;
        // `./a` (keluaran `tar -C d .`) berarti `a`; `./` sendiri adalah folder tujuan itu sendiri.
        while let Some(s) = nama.strip_prefix("./") { nama = s.to_string(); }
        let jenis = if jenis == Jenis::Berkas && nama.ends_with('/') { Jenis::Folder } else { jenis };
        if jenis == Jenis::Folder {
            if nama.is_empty() || nama == "." { continue; }
            if !nama.ends_with('/') { nama.push('/'); }
        } else if nama.ends_with('/') {
            return Err(format!("`{}` berakhiran `/` tapi bukan folder", nama));
        }
        periksa_nama(&nama)?;
        if jenis != Jenis::Berkas && ukuran != 0 {
            return Err(format!("`{}` ({}) punya isi {} byte", nama, jenis.kata(), ukuran));
        }
        if matches!(jenis, Jenis::Symlink | Jenis::Hardlink) && tautan.is_empty() {
            return Err(format!("`{}` adalah tautan tanpa tujuan", nama));
        }
        total = total.saturating_add(ukuran);
        if total > MAKS_TOTAL { return Err(format!("isi arsip lebih dari {} MiB — dianggap bom", MAKS_TOTAL >> 20)); }
        if hasil.len() >= MAKS_ENTRI { return Err(format!("arsip berisi lebih dari {} entri", MAKS_ENTRI)); }
        hasil.push(EntriTar { nama, jenis, tautan, ukuran, data: awal, exe: mode & 0o111 != 0 });
    }
    periksa_tabrakan(hasil.iter().map(|e| e.nama.as_str()))?;
    Ok(hasil)
}

// ── Builtin atas `NilaiK` ──

fn dict(mut f: Vec<(&str, NilaiK)>) -> NilaiK {
    f.sort_by(|a, b| a.0.cmp(b.0));
    NilaiK::Struktur { nama: "dict".into(), field: f.into_iter().map(|(k, v)| (k.to_string(), v)).collect(), tampil: String::new() }
}

fn gagal(pesan: String) -> Result<Keluar, String> { Ok(Keluar::Err(NilaiK::Str(pesan))) }

/// Isi satu entri sebagai byte atau teks, sesudah batas satu bacaan.
fn isi_jadi(fname: &str, dicari: &str, ukuran: u64, isi: impl FnOnce() -> Result<Vec<u8>, String>, teks: bool,
            asal: &str) -> Result<Keluar, String> {
    if ukuran > MAKS_SATU {
        return gagal(format!("{}: `{}` berukuran {} MiB, di atas {} MiB yang dibaca ke memori — \
                              pakai `{}::extract`", fname, dicari, ukuran >> 20, MAKS_SATU >> 20, asal));
    }
    Ok(match isi() {
        Err(g) => Keluar::Err(NilaiK::Str(format!("{}: {}", fname, g))),
        Ok(isi) if teks => match String::from_utf8(isi) {
            Ok(s) => Keluar::Ok(NilaiK::Str(s)),
            Err(_) => Keluar::Err(NilaiK::Str(format!("{}: `{}` bukan teks UTF-8 — baca byte-nya dengan `{}::read`",
                                                      fname, dicari, asal))),
        },
        Ok(isi) => Keluar::Ok(larik_byte(isi)),
    })
}

/// `zip::`/`tar::` `list`/`read`/`read_text` atas teks; bentuk lain (kalimat tipe salah) milik `jrgc`.
pub fn panggil(nama: &str, a: &[NilaiK], baca: &dyn Baca) -> Option<Result<Keluar, String>> {
    if !NAMA.contains(&nama) { return None; }
    let (asal, item) = nama.split_once("::")?;
    let jalur = match a.first() { Some(NilaiK::Str(s)) => s, _ => return None };
    let dicari = match (item, a.get(1)) {
        ("list", _) => None,
        (_, Some(NilaiK::Str(s))) => Some(s.as_str()),
        _ => return None,
    };
    let b = match baca.baca(jalur) {
        Ok(b) => b,
        Err(e) => return Some(gagal(format!("{} '{}': {}", nama, jalur, e))),
    };
    let teks = item == "read_text";
    Some(if asal == "zip" {
        let d = match zip_daftar(&b) { Ok(d) => d, Err(e) => return Some(gagal(format!("{} '{}': {}", nama, jalur, e))) };
        match dicari {
            None => Ok(Keluar::Ok(NilaiK::Larik { isi: d.iter().map(|e| dict(vec![
                ("nama", NilaiK::Str(e.nama.clone())),
                ("ukuran", NilaiK::Int(e.ukuran as i128)),
                ("mampat", NilaiK::Int(e.mampat as i128)),
                ("folder", NilaiK::Bool(e.folder)),
            ])).collect(), tampil: String::new() })),
            Some(dicari) => match d.iter().find(|e| e.nama == dicari) {
                None => gagal(format!("{}: tidak ada `{}` di arsip", nama, dicari)),
                Some(e) if e.folder => gagal(format!("{}: `{}` adalah folder", nama, dicari)),
                Some(e) => isi_jadi(nama, dicari, e.ukuran, || zip_isi(&b, e), teks, asal),
            },
        }
    } else {
        let b = match buka_mampat(b).and_then(|b| tar_daftar(&b).map(|d| (b, d))) {
            Ok(x) => x,
            Err(e) => return Some(gagal(format!("{} '{}': {}", nama, jalur, e))),
        };
        let (b, d) = (&b.0, &b.1);
        match dicari {
            None => Ok(Keluar::Ok(NilaiK::Larik { isi: d.iter().map(|e| {
                let mut f = vec![
                    ("nama", NilaiK::Str(e.nama.clone())),
                    ("ukuran", NilaiK::Int(e.ukuran as i128)),
                    ("folder", NilaiK::Bool(e.jenis == Jenis::Folder)),
                    ("jenis", NilaiK::Str(e.jenis.kata().into())),
                ];
                if matches!(e.jenis, Jenis::Symlink | Jenis::Hardlink) { f.push(("tautan", NilaiK::Str(e.tautan.clone()))); }
                dict(f)
            }).collect(), tampil: String::new() })),
            Some(dicari) => match d.iter().find(|e| e.nama == dicari || e.nama.strip_suffix('/') == Some(dicari)) {
                None => gagal(format!("{}: tidak ada `{}` di arsip", nama, dicari)),
                Some(e) if e.jenis != Jenis::Berkas => {
                    let tujuan = if e.tautan.is_empty() { String::new() } else { format!(" ke `{}`", e.tautan) };
                    gagal(format!("{}: `{}` adalah {}{}, bukan berkas", nama, dicari, e.jenis.kata(), tujuan))
                }
                Some(e) => isi_jadi(nama, dicari, e.ukuran, || Ok(b[e.data..e.data + e.ukuran as usize].to_vec()), teks, asal),
            },
        }
    })
}
