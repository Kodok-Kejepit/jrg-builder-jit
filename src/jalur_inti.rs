// src/jalur_inti.rs — aturan nama jalur relatif (penjaga `zip::`/`tar::`) dan `fs::safe_join`, tanpa `std`.
// SALINAN PERSISNYA di `runtime/src/jalur_inti.rs`, dijaga tes. Sistem berkasnya dititipkan lewat `Berkas`, jadi
// `jrgc` dan jembatan mini runtime (juga kernel `--bebas`) menjawab dengan satu definisi.
use alloc::format;
use alloc::string::{String, ToString};

/// Nama yang dilayani inti ini, untuk jembatan mini dan codegen.
pub const NAMA: &[&str] = &["fs::safe_join"];

/// Yang dibutuhkan `gabung_aman` dari sistem berkas mesinnya.
pub trait Berkas {
    /// Jalur asli (`realpath`) dan apakah ia folder; `Err` berisi kalimat `host::galat_io`.
    fn asli(&self, p: &str) -> Result<(String, bool), String>;
    /// `lstat`: `None` kalau tidak ada, `Some(true)` kalau tautan simbolik.
    fn tautan(&self, p: &str) -> Option<bool>;
}

/// Kenapa `nama` tidak aman jadi jalur relatif di bawah sebuah folder — aturan yang sama untuk arsip
/// dan `fs::safe_join`; `None` kalau aman.
pub fn alasan_jalur(nama: &str) -> Option<&'static str> {
    let inti = nama.strip_suffix('/').unwrap_or(nama);
    if inti.is_empty() { Some("namanya kosong") }
        else if nama.len() > 4096 { Some("namanya lebih dari 4096 byte") }
        else if nama.contains('\0') || nama.chars().any(|c| c.is_control()) { Some("namanya memuat karakter kendali") }
        else if nama.contains('\\') { Some("memuat `\\` — di Windows itu pemisah folder") }
        else if nama.starts_with('/') { Some("jalur absolut") }
        else if nama.as_bytes().get(1) == Some(&b':') { Some("diawali huruf drive") }
        else if inti.split('/').any(|b| b.is_empty()) { Some("memuat bagian jalur kosong (`//`)") }
        else if inti.split('/').any(|b| b == "..") { Some("memuat `..` — bisa keluar dari folder tujuan") }
        else if inti.split('/').any(|b| b == ".") { Some("memuat `.` sebagai bagian jalur") }
        else if cfg!(windows) && inti.split('/').any(nama_windows_terlarang) {
            Some("bagian jalurnya tidak sah di Windows (`:`, nama perangkat, atau titik/spasi di ujung)")
        }
        else { None }
}

/// `CON`, `a:b` (aliran data), `x.` — Windows membaca ketiganya sebagai sesuatu yang lain.
fn nama_windows_terlarang(b: &str) -> bool {
    let dasar = b.split('.').next().unwrap_or("").to_ascii_uppercase();
    b.contains(':') || b.ends_with('.') || b.ends_with(' ')
        || ["CON", "PRN", "AUX", "NUL"].contains(&dasar.as_str())
        || (dasar.len() == 4 && (dasar.starts_with("COM") || dasar.starts_with("LPT"))
            && dasar.as_bytes()[3].is_ascii_digit())
}

/// `Path::push`: garis miring cuma ditambahkan kalau `a` belum berakhir dengannya.
fn sambung(a: &str, b: &str) -> String {
    if a.ends_with('/') { format!("{}{}", a, b) } else { format!("{}/{}", a, b) }
}

/// `Path::starts_with` atas dua jalur asli (tanpa `.`, `..` dan `//`): per komponen, bukan per huruf.
fn di_bawah(t: &str, akar: &str) -> bool {
    t == akar || akar == "/" || (t.starts_with(akar) && t.as_bytes().get(akar.len()) == Some(&b'/'))
}

/// `fs::safe_join(dasar, relatif)`: aturan nama dari penjaga arsip, lalu tiap bagian yang sudah ada diperiksa —
/// tautan simbolik boleh selama tujuannya tetap di dalam `dasar`.
pub fn gabung_aman(dasar: &str, rel: &str, b: &dyn Berkas) -> Result<String, String> {
    if dasar.is_empty() || dasar.contains('\0') {
        return Err("folder dasar kosong atau memuat NUL".into());
    }
    let akar_asli = match b.asli(dasar) {
        Ok((p, true)) => p,
        Ok(_) => return Err(format!("folder dasar `{}` bukan folder", dasar)),
        Err(e) => return Err(format!("folder dasar `{}`: {}", dasar, e)),
    };
    // Diperiksa SEBELUM garis miring ekor dibuang: `"/"` dulu jadi `""` lalu menjawab `dasar` (AGI-20261119-26).
    if !rel.is_empty() {
        if let Some(alasan) = alasan_jalur(rel) {
            return Err(format!("`{}` ditolak: {}", rel.escape_debug(), alasan));
        }
    }
    let inti = rel.strip_suffix('/').unwrap_or(rel);
    if inti.is_empty() { return Ok(dasar.to_string()); }
    let mut p = dasar.to_string();
    for (i, bagian) in inti.split('/').enumerate() {
        p = sambung(&p, bagian);
        match b.tautan(&p) {
            Some(true) => {
                let nama = inti.split('/').take(i + 1).collect::<alloc::vec::Vec<_>>().join("/");
                match b.asli(&p) {
                    Ok((t, _)) if di_bawah(&t, &akar_asli) => {}
                    Ok(_) => return Err(format!("`{}` adalah tautan simbolik ke luar folder dasar", nama)),
                    Err(_) => return Err(format!("`{}` adalah tautan simbolik yang tujuannya tidak ada", nama)),
                }
            }
            Some(false) => {}
            None => break,
        }
    }
    Ok(sambung(dasar, inti))
}
