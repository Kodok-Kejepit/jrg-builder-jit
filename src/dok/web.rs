//! `dok::` untuk web: cookie, sesi bertanda tangan, kata sandi, dan template.

use crate::interpreter::{err_value, ok_value, Value};

use super::crypto::acak_aman;

// ─────────────────────────────────────────────────────────────────────────
// Pembantu
// ─────────────────────────────────────────────────────────────────────────

/// Argumen yang ISINYA dipakai (nama, rahasia, kata sandi, template, path) harus
/// teks: dulu nilai apa pun di-Display, jadi `dok::password_hash(f)` meng-hash
/// teks `<closure>` dan `dok::cookie_get(req, nil)` mencari cookie bernama "nil".
fn teks_arg(v: Option<&Value>, nama: &str, peran: &str) -> Result<String, String> {
    match v {
        Some(Value::Str(s)) => Ok(String::clone(&s.clone())),
        Some(lain) => Err(crate::interpreter::pesan_arg_harus_teks(nama, peran, &lain.type_name())),
        None => Err(format!("{}: argumennya kurang", nama)),
    }
}

/// Argumen yang DIRENDER jadi teks (nilai cookie/header, isi yang di-escape).
fn render_arg(v: Option<&Value>, nama: &str) -> Result<String, String> {
    match v {
        Some(Value::Str(s)) => Ok(String::clone(&s.clone())),
        Some(lain) => Ok(format!("{}", lain)),
        None => Err(format!("{}: argumennya kurang", nama)),
    }
}

/// Field yang boleh dibaca template: field privat struct dan isi pegangan pustaka tidak terlihat dari pustaka,
/// aturan yang sama dengan `json::`/`dok::json_*` (AGI-20261119-40).
fn ladang_template<'a>(v: &'a Value, nama: &str) -> Option<&'a Value> {
    if let Value::Struct { name, .. } = v {
        if name != "dict" {
            if crate::interpreter::galat_index::HANDLE_PUSTAKA.contains(&name.as_str())
                && crate::vm::visibilitas::field_dideklarasikan(name).is_none() { return None; }
            if crate::vm::visibilitas::periksa(name, nama, None).is_err() { return None; }
        }
    }
    ladang(v, nama)
}

fn ladang<'a>(v: &'a Value, nama: &str) -> Option<&'a Value> {
    match v {
        Value::Struct { fields, .. } => fields.get(nama),
        _ => None,
    }
}


// ─────────────────────────────────────────────────────────────────────────
// Cookie
// ─────────────────────────────────────────────────────────────────────────

/// `dok::cookie_get(req, nama)` → `Option<string>`.
pub fn cookie_get(args: &[Value]) -> Result<Value, String> {
    let req = args.get(0).ok_or("dok::cookie_get(req, nama)")?;
    // `DokRequest` dari servernya, atau dict yang ditulis tes handler; struct lain
    // (router, soket) dulu diterima dan dijawab `None`.
    if !matches!(req, Value::Struct { name, .. } if name == "DokRequest" || name == "dict") {
        return Err(format!("dok::cookie_get: argumen ke-1 harus request (`DokRequest`, atau dict \
                            ber-`headers`), dapat `{}`", req.type_name()));
    }
    let nama = teks_arg(args.get(1), "dok::cookie_get", "nama cookie-nya")?;
    let Some(Value::Array(hs)) = ladang(req, "headers") else {
        return Ok(Value::Enum { type_name: "Option".into(), variant: "None".into(), payload: None });
    };
    for h in hs.iter() {
        let Value::Tuple(t) = h else { continue };
        if t.len() != 2 { continue; }
        let (Value::Str(k), Value::Str(v)) = (&t[0], &t[1]) else { continue };
        if !k.eq_ignore_ascii_case("cookie") { continue; }
        for bagian in v.split(';') {
            let bagian = bagian.trim();
            let Some((bk, bv)) = bagian.split_once('=') else { continue };
            if bk.trim() == nama {
                return Ok(Value::Enum {
                    type_name: "Option".into(), variant: "Some".into(),
                    payload: Some(Box::new(Value::Str(std::sync::Arc::new(bv.trim().to_string())))),
                });
            }
        }
    }
    Ok(Value::Enum { type_name: "Option".into(), variant: "None".into(), payload: None })
}

/// `token` RFC 6265/7230: huruf, angka dan `!#$%&'*+-.^_`|~`.
fn token_cookie(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

/// `cookie-octet` RFC 6265: ASCII tampak kecuali `"` `,` `;` `\`.
fn oktet_cookie(b: u8) -> bool {
    (0x21..=0x7e).contains(&b) && !matches!(b, b'"' | b',' | b';' | b'\\')
}

/// Atribut teks tidak boleh membawa `;` atau karakter kendali — dulu `path: "/; Domain=x"` lolos.
fn periksa_atribut(k: &str, t: &str) -> Result<(), String> {
    let salah = match k {
        "path" => t.chars().find(|&c| c == ';' || c.is_control()),
        "domain" => t.chars().find(|&c| !(c.is_ascii_alphanumeric() || c == '.' || c == '-')),
        _ => {
            let ok = ["", "strict", "lax", "none"].iter().any(|v| t.eq_ignore_ascii_case(v));
            if ok { return Ok(()); }
            return Err(format!("dok::cookie_set: `same_site` cuma \"Strict\", \"Lax\", \"None\" atau \"\", \
                                dapat `{}`", t.escape_debug()));
        }
    };
    match salah {
        Some(c) => Err(format!("dok::cookie_set: opsi `{}` memuat `{}` yang tidak boleh ada di sana", k, c.escape_debug())),
        None => Ok(()),
    }
}

/// `dok::cookie_set(resp, nama, nilai, opsi?)` → respons baru.
pub fn cookie_set(args: &[Value]) -> Result<Value, String> {
    let resp = args.get(0).cloned().ok_or("dok::cookie_set(resp, nama, nilai, opsi?)")?;
    let nama = teks_arg(args.get(1), "dok::cookie_set", "nama cookie-nya")?;
    let nilai = render_arg(args.get(2), "dok::cookie_set")?;
    if nama.is_empty() || !nama.bytes().all(token_cookie) {
        return Err(format!("dok::cookie_set: nama cookie `{}` tidak sah — cuma huruf, angka dan \
                            `!#$%&'*+-.^_`|~` (RFC 6265)", nama.escape_debug()));
    }
    // Nilai ber-`;` dulu menyisipkan atribut (`x; Domain=evil`), kelas CVE-2024-47764.
    if let Some(c) = nilai.chars().find(|&c| !(c.is_ascii() && oktet_cookie(c as u8))) {
        return Err(format!("dok::cookie_set: nilai cookie `{}` memuat `{}` yang tidak boleh ada di \
                            cookie (spasi, `\"`, `,`, `;`, `\\`, karakter kendali, non-ASCII) — \
                            bungkus dengan `dok::url_encode(nilai)` dan buka dengan `dok::url_decode`",
                           nama, c.escape_debug()));
    }

    let opsi = args.get(3);
    // Opsi yang salah nama atau salah tipe dulu DIABAIKAN diam-diam (`maxAge`,
    // `secure: "ya"`) — cookie-nya tetap terpasang, tanpa pengaturan yang ditulis.
    if let Some(o) = opsi {
        let Value::Struct { fields, .. } = o else {
            return Err(format!("dok::cookie_set: argumen ke-4 (opsi) harus dict, dapat `{}`", o.type_name()));
        };
        for (k, v) in fields.iter() {
            let sah = match k.as_str() {
                "path" | "domain" | "same_site" => matches!(v, Value::Str(_)),
                "max_age" => matches!(v, Value::Int(_)),
                "http_only" | "secure" => matches!(v, Value::Bool(_)),
                _ => return Err(format!("dok::cookie_set: opsi `{}` tidak dikenal — yang ada: \
                                         path, domain, max_age, http_only, secure, same_site", k)),
            };
            if !sah {
                return Err(format!("dok::cookie_set: opsi `{}` bertipe salah, dapat `{}`", k, v.type_name()));
            }
            if let Value::Str(t) = v { periksa_atribut(k, t)?; }
        }
    }
    let ambil = |k: &str| -> Option<Value> { opsi.and_then(|o| ladang(o, k).cloned()) };
    let bool_opsi = |k: &str, bawaan: bool| -> bool {
        match ambil(k) { Some(Value::Bool(b)) => b, _ => bawaan }
    };

    let mut c = format!("{}={}", nama, nilai);
    let path = match ambil("path") { Some(Value::Str(s)) => s, _ => std::sync::Arc::new("/".to_string()) };
    c.push_str(&format!("; Path={}", path));
    if let Some(Value::Int(n)) = ambil("max_age") { c.push_str(&format!("; Max-Age={}", n)); }
    if let Some(Value::Str(d)) = ambil("domain") { c.push_str(&format!("; Domain={}", d)); }
    if bool_opsi("http_only", true) { c.push_str("; HttpOnly"); }
    if bool_opsi("secure", false) { c.push_str("; Secure"); }
    let same = match ambil("same_site") { Some(Value::Str(s)) => s, _ => std::sync::Arc::new("Lax".to_string()) };
    // Peramban MEMBUANG diam-diam cookie `SameSite=None` tanpa `Secure`.
    if same.eq_ignore_ascii_case("none") && !bool_opsi("secure", false) {
        return Err("dok::cookie_set: `same_site: \"None\"` butuh `secure: true` — tanpa itu peramban \
                    membuang cookie-nya tanpa pesan".to_string());
    }
    if !same.is_empty() { c.push_str(&format!("; SameSite={}", same)); }

    tambah_header(resp, "Set-Cookie", &c, "dok::cookie_set")
}

/// `dok::header_set(resp, nama, nilai)` → respons baru.
pub fn header_set(args: &[Value]) -> Result<Value, String> {
    let resp = args.get(0).cloned().ok_or("dok::header_set(resp, nama, nilai)")?;
    let nama = teks_arg(args.get(1), "dok::header_set", "nama header-nya")?;
    let nilai = render_arg(args.get(2), "dok::header_set")?;
    tambah_header(resp, &nama, &nilai, "dok::header_set")
}

/// `fungsi`: nama yang DITULIS pemakai — dulu `cookie_set` melapor atas nama `header_set`.
fn tambah_header(resp: Value, nama: &str, nilai: &str, fungsi: &str) -> Result<Value, String> {
    let Value::Struct { name, fields } = resp else {
        return Err(format!("{}: argumen ke-1 harus respons (mis. dari `dok::text`), dapat `{}`",
                           fungsi, resp.type_name()));
    };
    if name != "DokResponse" {
        return Err(format!("{}: argumen ke-1 harus respons, dapat `{}`", fungsi, name));
    }
    let mut f = (*fields).clone();
    let mut hs = match f.get("headers") { Some(Value::Array(a)) => (**a).clone(), _ => Vec::new() };
    hs.push(Value::Tuple(vec![Value::Str(std::sync::Arc::new(nama.to_string())), Value::Str(std::sync::Arc::new(nilai.to_string()))].into()));
    f.insert("headers".to_string(), Value::Array(hs.into()));
    Ok(Value::Struct { name, fields: f.into() })
}

// ─────────────────────────────────────────────────────────────────────────
// Sesi bertanda tangan
// ─────────────────────────────────────────────────────────────────────────

/// Jam dan sumber acak `jrgc` untuk inti bersama `web_inti`.
struct HostJrgc;

impl crate::web_inti::Lingkungan for HostJrgc {
    fn detik(&self) -> Option<i128> { crate::host::sejak_epoch().map(|d| d.as_secs() as i128) }
    fn acak(&self, n: usize, siapa: &str) -> Result<Vec<u8>, String> { acak_aman(n, siapa) }
}

/// Builtin milik `web_inti` atas `Value`; `None` kalau bentuk nilainya butuh penyandi/penampil `jrgc`.
pub(crate) fn lewat_web(nama: &str, args: &[Value]) -> Option<Result<Value, String>> {
    let a: Vec<crate::nilai_k::NilaiK> = args.iter().map(super::numeric::ke_nilai).collect();
    crate::web_inti::panggil(nama, &a, &HostJrgc).map(|r| r.map(super::numeric::dari_keluar))
}

fn pasti(nama: &str, args: &[Value]) -> Result<Value, String> {
    lewat_web(nama, args).expect("bentuk apa pun dijawab web_inti")
}

pub use crate::web_inti::{csrf_sah, loloskan_html, mac_csrf, pbkdf2};

/// `dok::session_encode(data, rahasia)` → string `muatan.capwaktu.tandatangan`; data berisi struct/enum lewat
/// penyandi JSON `jrgc`, tanda tangannya tetap `web_inti::sesi_tanda`.
pub fn session_encode(args: &[Value]) -> Result<Value, String> {
    if let Some(r) = lewat_web("dok::session_encode", args) { return r; }
    let data = args.get(0).ok_or("dok::session_encode(data, rahasia)")?;
    let rahasia = teks_arg(args.get(1), "dok::session_encode", "rahasianya")?;
    let json = super::json::encode(data)?;
    let kini = crate::host::sejak_epoch().map(|d| d.as_secs() as i128).ok_or_else(||
        "dok::session_encode: jam sistem tidak bisa dibaca, jadi umur token tidak bisa diperiksa".to_string())?;
    Ok(Value::teks(crate::web_inti::sesi_tanda(&json, &rahasia, kini)))
}

/// `dok::session_decode(teks, rahasia, umur_detik?)` → `Result<data, string>` (CWE-613: cap waktu ikut ditandatangani).
pub fn session_decode(args: &[Value]) -> Result<Value, String> {
    if let Some(r) = lewat_web("dok::session_decode", args) { return r; }
    teks_arg(args.get(0), "dok::session_decode", "teks sesinya")?;
    teks_arg(args.get(1), "dok::session_decode", "rahasianya")?;
    Err(format!("dok::session_decode: umur_detik harus bilangan bulat 1 sampai 315360000 (sepuluh tahun), dapat {}",
                crate::kutip_inti::kutip(args.get(2).map(|v| v.to_string()).unwrap_or_default())))
}

pub fn password_hash(args: &[Value]) -> Result<Value, String> { pasti("dok::password_hash", args) }
pub fn password_verify(args: &[Value]) -> Result<Value, String> { pasti("dok::password_verify", args) }
pub fn password_needs_rehash(args: &[Value]) -> Result<Value, String> { pasti("dok::password_needs_rehash", args) }
pub fn csrf_token(args: &[Value]) -> Result<Value, String> { pasti("dok::csrf_token", args) }
pub fn csrf_verify(args: &[Value]) -> Result<Value, String> { pasti("dok::csrf_verify", args) }

/// `dok::escape_html(s)` → string; wadah dirender penampil `jrgc`.
pub fn escape_html(args: &[Value]) -> Result<Value, String> {
    if let Some(r) = lewat_web("dok::escape_html", args) { return r; }
    let s = render_arg(args.get(0), "dok::escape_html")?;
    Ok(Value::Str(std::sync::Arc::new(loloskan_html(&s))))
}

fn nilai_ke_teks(v: &Value) -> String {
    match v { Value::Str(s) => String::clone(&s.clone()), lain => format!("{}", lain) }
}

fn benar(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Nil => false,
        Value::Int(n) => *n != 0,
        Value::Float(f) => crate::interpreter::float_truthy(*f),
        Value::Str(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Enum { variant, .. } => variant != "None",
        _ => true,
    }
}

/// Cari `nama` di dalam `data`, mendukung `a.b.c` dan `.` (nilai sekarang).
fn cari(data: &[(&str, Value)], konteks: &Value, jalur: &str) -> Option<Value> {
    if jalur == "." { return Some(konteks.clone()); }
    let mut bagian = jalur.split('.');
    let pertama = bagian.next()?;
    let mut kini = data.iter().rev().find(|(k, _)| *k == pertama).map(|(_, v)| v.clone())
        .or_else(|| ladang_template(konteks, pertama).cloned())?;
    for b in bagian {
        kini = ladang_template(&kini, b).cloned()?;
    }
    Some(kini)
}

/// Data template harus dict atau struct: nilai lain dulu dibaca sebagai konteks KOSONG,
/// jadi `dok::render("halo {{ x }}", 5)` menjawab `halo ` tanpa sepatah kata.
fn data_template(v: Option<&Value>, fungsi: &str) -> Result<Value, String> {
    match v {
        None => Ok(Value::Nil),
        Some(d @ Value::Struct { .. }) => Ok(d.clone()),
        Some(lain) => Err(format!("{}: argumen ke-2 (datanya) harus dict atau struct, dapat `{}`",
                                  fungsi, lain.type_name())),
    }
}

/// `dok::render(template, data)` → `Result<string, string>`.
pub fn render(args: &[Value]) -> Result<Value, String> {
    let tpl = teks_arg(args.get(0), "dok::render", "template-nya")?;
    let data = data_template(args.get(1), "dok::render")?;
    match render_str(&tpl, &data) {
        Ok(s) => Ok(ok_value(Value::Str(std::sync::Arc::new(s)))),
        Err(e) => Ok(err_value(e)),
    }
}

/// `dok::render_file(path, data)` → `Result<string, string>`.
pub fn render_file(args: &[Value]) -> Result<Value, String> {
    let path = teks_arg(args.get(0), "dok::render_file", "path-nya")?;
    let data = data_template(args.get(1), "dok::render_file")?;
    let tpl = match crate::host::baca_teks(&path) {
        Ok(s) => s,
        Err(e) => return Ok(err_value(format!("dok::render_file `{}`: {}", path, crate::host::galat_io(&e)))),
    };
    match render_str(&tpl, &data) {
        Ok(s) => Ok(ok_value(Value::Str(std::sync::Arc::new(s)))),
        Err(e) => Ok(err_value(e)),
    }
}

pub fn render_str(tpl: &str, data: &Value) -> Result<String, String> {
    let mut lingkup: Vec<(&str, Value)> = Vec::new();
    let mut out = String::with_capacity(tpl.len());
    let mut jejak = super::konteks_html::Jejak::baru();
    render_bagian(tpl, data, &mut lingkup, 0, &mut out, &mut jejak)?;
    Ok(out)
}

/// Tulis lalu baca konteks HTML-nya; `aman` = nilai yang diloloskan, dicek tempatnya dulu.
fn tulis(out: &mut String, jejak: &mut super::konteks_html::Jejak, teks: &str, aman: Option<&str>) -> Result<(), String> {
    if let Some(nama) = aman {
        jejak.periksa_nilai(nama)?;
        out.push_str(&loloskan_html(teks));
    } else {
        out.push_str(teks);
    }
    jejak.maju(out);
    Ok(())
}

/// Batas kedalaman blok bersarang.
const MAKS_SARANG: usize = 64;

fn render_bagian(
    tpl: &str, konteks: &Value, lingkup: &mut Vec<(&str, Value)>, dalam: usize,
    out: &mut String, jejak: &mut super::konteks_html::Jejak,
) -> Result<(), String> {
    if dalam > MAKS_SARANG {
        return Err(format!("dok::render: blok bersarang lebih dari {} tingkat", MAKS_SARANG));
    }
    let mut sisa = tpl;
    while let Some(i) = sisa.find("{{") {
        tulis(out, jejak, &sisa[..i], None)?;
        // `{{{ v }}}` = `{{& v }}` (Mustache); dulu dibaca nama `{ v` dan menyisakan `}`.
        if let Some(dalam3) = sisa[i + 2..].strip_prefix('{') {
            let Some(j) = dalam3.find("}}}") else {
                return Err("dok::render: ada `{{{` yang tidak ditutup `}}}`".to_string());
            };
            let teks = cari(lingkup, konteks, dalam3[..j].trim()).map(|x| nilai_ke_teks(&x)).unwrap_or_default();
            tulis(out, jejak, &teks, None)?;
            sisa = &dalam3[j + 3..];
            continue;
        }
        let ekor = &sisa[i + 2..];
        let Some(j) = ekor.find("}}") else {
            return Err("dok::render: ada `{{` yang tidak ditutup `}}`".to_string());
        };
        let isi = ekor[..j].trim();
        let setelah = &ekor[j + 2..];

        if let Some(nama) = isi.strip_prefix('!') {
            let _ = nama;
            sisa = setelah;
            continue;
        }
        if let Some(sisa_tag) = isi.strip_prefix('#') {
            let tag = sisa_tag.trim();
            let (kata, arg) = tag.split_once(char::is_whitespace)
                .map(|(a, b)| (a.trim(), b.trim()))
                .ok_or_else(|| format!("dok::render: blok `{{{{#{}}}}}` butuh nama", tag))?;
            let (badan, lanjut) = ambil_badan(setelah, kata)?;
            match kata {
                "if" => {
                    let (benar_bagian, salah_bagian) = pisah_else(badan);
                    let v = cari(lingkup, konteks, arg).unwrap_or(Value::Nil);
                    let dipakai = if benar(&v) { benar_bagian } else { salah_bagian };
                    render_bagian(dipakai, konteks, lingkup, dalam + 1, out, jejak)?;
                }
                "each" => {
                    let v = cari(lingkup, konteks, arg).unwrap_or(Value::Nil);
                    // Tipenya diambil SEBELUM `v` dipindah oleh `let ...
                    let tipe = v.type_name();
                    let Value::Array(items) = v else {
                        return Err(format!(
                            "dok::render: `{{{{#each {}}}}}` butuh array, dapat `{}`",
                            arg, tipe));
                    };
                    for (idx, it) in items.iter().enumerate() {
                        lingkup.push(("@index", Value::Int(idx as i128)));
                        let r = render_bagian(badan, it, lingkup, dalam + 1, out, jejak);
                        lingkup.pop();
                        r?;
                    }
                }
                lain => return Err(format!("dok::render: blok `{}` tidak dikenal", lain)),
            }
            sisa = lanjut;
            continue;
        }
        if isi.starts_with('/') {
            return Err(format!("dok::render: `{{{{{}}}}}` tanpa blok pembuka", isi));
        }
        // Nilai.
        let (jalur, mentah) = match isi.strip_prefix('&') {
            Some(sisa_j) => (sisa_j.trim(), true),
            None => (isi, false),
        };
        let v = cari(lingkup, konteks, jalur);
        let teks = match v {
            Some(x) => nilai_ke_teks(&x),
            // Nama yang tidak ada jadi kosong, bukan galat.
            None => String::new(),
        };
        tulis(out, jejak, &teks, (!mentah).then_some(jalur))?;
        sisa = setelah;
    }
    tulis(out, jejak, sisa, None)
}

/// Ambil badan sebuah blok sampai `{{/kata}}` yang sepadan, hormati sarang.
fn ambil_badan<'a>(s: &'a str, kata: &str) -> Result<(&'a str, &'a str), String> {
    let buka = format!("#{}", kata);
    let tutup = format!("/{}", kata);
    let mut dalam = 1usize;
    let mut pos = 0usize;
    while let Some(i) = s[pos..].find("{{") {
        let mulai = pos + i;
        let Some(j) = s[mulai + 2..].find("}}") else { break };
        let isi = s[mulai + 2..mulai + 2 + j].trim();
        let akhir = mulai + 2 + j + 2;
        let tanpa_spasi: String = isi.chars().filter(|c| !c.is_whitespace()).collect();
        if tanpa_spasi.starts_with(&buka) { dalam += 1; }
        else if tanpa_spasi == tutup {
            dalam -= 1;
            if dalam == 0 { return Ok((&s[..mulai], &s[akhir..])); }
        }
        pos = akhir;
    }
    Err(format!("dok::render: blok `{{{{#{}}}}}` tidak ditutup `{{{{/{}}}}}`", kata, kata))
}

/// Pisahkan badan `if` di `{{else}}` teratas.
fn pisah_else(badan: &str) -> (&str, &str) {
    let mut dalam = 0usize;
    let mut pos = 0usize;
    while let Some(i) = badan[pos..].find("{{") {
        let mulai = pos + i;
        let Some(j) = badan[mulai + 2..].find("}}") else { break };
        let isi = badan[mulai + 2..mulai + 2 + j].trim();
        let akhir = mulai + 2 + j + 2;
        if isi.starts_with('#') { dalam += 1; }
        else if isi.starts_with('/') { dalam = dalam.saturating_sub(1); }
        else if dalam == 0 && isi == "else" {
            return (&badan[..mulai], &badan[akhir..]);
        }
        pos = akhir;
    }
    (badan, "")
}

#[cfg(test)]
mod tes {
    use super::*;
    use crate::kripto_inti::hmac_sha256;
    use std::collections::HashMap;
    fn b64url(b: &[u8]) -> String { crate::kripto_inti::base64url_encode_bytes(b) }

    fn obj(pasang: &[(&str, Value)]) -> Value {
        let mut f = HashMap::new();
        for (k, v) in pasang { f.insert(k.to_string(), v.clone()); }
        Value::Struct { name: "JsonObject".to_string(), fields: f.into() }
    }

    #[test]
    fn sandi_panjang_tidak_dihash_tiap_putaran() {
        // Hasilnya tetap PBKDF2 baku: putaran pertama HMAC dengan kunci aslinya.
        let kata = vec![b'a'; 100_000];
        let mut pesan = b"garam".to_vec();
        pesan.extend_from_slice(&1u32.to_be_bytes());
        let u1 = hmac_sha256(&kata, &pesan);
        assert_eq!(pbkdf2(&kata, b"garam", 1, 32), u1.to_vec());
        let t = std::time::Instant::now();
        pbkdf2(&kata, b"garam", 20_000, 32);
        assert!(t.elapsed().as_secs() < 5, "sandi panjang masih dihash tiap putaran");
    }

    #[test]
    fn token_csrf_terikat_dan_berumur() {
        let r = "rahasia-yang-panjangnya-32-byte!";
        let acak = "AAAAAAAAAAAAAAAAAAAAAA";
        let t = format!("1000.{}.{}", acak, mac_csrf(r, "sesi-a", "1000", acak));
        assert!(csrf_sah(&t, r, "sesi-a", 600, 1500));
        assert!(!csrf_sah(&t, r, "sesi-b", 600, 1500), "token sesi lain");
        assert!(!csrf_sah(&t, "rahasia-lain-yang-juga-32-byte!!", "sesi-a", 600, 1500));
        assert!(!csrf_sah(&t, r, "sesi-a", 600, 1601), "kedaluwarsa");
        assert!(!csrf_sah(&t, r, "sesi-a", 600, 900), "dari masa depan");
        assert!(!csrf_sah(&format!("01000.{}", &t[5..]), r, "sesi-a", 600, 1500), "ejaan kedua");
        assert!(!csrf_sah("", r, "sesi-a", 600, 1500));
        // Ikatan tak ambigu: `ab` + waktu `1` lawan `a` + ...; tanda sesi tidak bisa jadi token.
        assert_ne!(mac_csrf(r, "a", "1", acak), mac_csrf(r, "a\01", "", acak));
        let sesi = b64url(&hmac_sha256(r.as_bytes(), b"1000"));
        assert!(!csrf_sah(&format!("1000.{}.{}", acak, sesi), r, "sesi-a", 600, 1500));
    }

    #[test]
    fn html_diloloskan_secara_bawaan() {
        let d = obj(&[("n", Value::teks("<script>alert(1)</script>"))]);
        let hasil = render_str("halo {{n}}", &d).unwrap();
        assert!(!hasil.contains("<script>"), "HTML tidak diloloskan: {}", hasil);
        assert!(hasil.contains("&lt;script&gt;"), "{}", hasil);
        // Dan yang mentah harus ditulis eksplisit.
        let mentah = render_str("halo {{& n}}", &d).unwrap();
        assert!(mentah.contains("<script>"), "{}", mentah);
    }

    #[test]
    fn nilai_ditempatkan_menurut_konteks_html() {
        let d = obj(&[("u", Value::teks("javascript:alert(1)")), ("a", Value::teks("java")),
                      ("ok", Value::teks("/x?a=1&b=2")), ("t", Value::teks("a onmouseover=x"))]);
        // URL berbahaya diganti penanda, juga kalau skemanya dirangkai dari dua nilai atau nilai dan teks.
        assert_eq!(render_str("<a href=\"{{u}}\">k</a>", &d).unwrap(), "<a href=\"#jrg-url-ditolak\">k</a>");
        assert_eq!(render_str("<a href='{{a}}script:x'>", &d).unwrap(), "<a href='#jrg-url-ditolak'>");
        assert_eq!(render_str("<img alt=\"{{u}}\" SRC = \"{{ok}}\">", &d).unwrap(),
                   "<img alt=\"javascript:alert(1)\" SRC = \"/x?a=1&amp;b=2\">");
        // Templat sendiri boleh menulis skema apa pun; yang diperiksa cuma nilai dari data.
        assert_eq!(render_str("<a href=\"javascript:void(0)\">{{a}}</a>", &d).unwrap(),
                   "<a href=\"javascript:void(0)\">java</a>");
        for (tpl, kata) in [("<script>var x = '{{t}}'</script>", "<script>"),
                            ("<b onclick=\"f('{{t}}')\">", "onclick"), ("<p style=\"{{t}}\">", "style"),
                            ("<p title={{t}}>", "tanpa tanda kutip"), ("<p {{t}}>", "di dalam tag"),
                            ("<{{t}}>", "di dalam tag"), ("<iframe srcdoc=\"{{t}}\">", "srcdoc")] {
            let e = render_str(tpl, &d).unwrap_err();
            assert!(e.contains(kata), "{} -> {}", tpl, e);
        }
        // Sesudah elemen mentah ditutup, teks biasa lagi; textarea dan komentar meloloskan.
        assert_eq!(render_str("<script>1<2</SCRIPT ><p>{{t}}<textarea>{{t}}</textarea><!-- {{t}} -->", &d).unwrap(),
                   "<script>1<2</SCRIPT ><p>a onmouseover=x<textarea>a onmouseover=x</textarea><!-- a onmouseover=x -->");
        // Blok di dalam tag tetap jalan, dan yang mentah tidak diperiksa.
        assert_eq!(render_str("<input {{#if a}}checked{{/if}} value=\"{{a}}\">", &d).unwrap(),
                   "<input checked value=\"java\">");
        assert_eq!(render_str("<script>{{{t}}}</script>", &d).unwrap(), "<script>a onmouseover=x</script>");
    }

    #[test]
    fn blok_bersarang_dan_else() {
        let d = obj(&[
            ("ada", Value::Bool(true)),
            ("kosong", Value::Bool(false)),
            ("xs", Value::Array(vec![Value::Int(1), Value::Int(2)].into())),
        ]);
        assert_eq!(render_str("{{#if ada}}Y{{else}}N{{/if}}", &d).unwrap(), "Y");
        assert_eq!(render_str("{{#if kosong}}Y{{else}}N{{/if}}", &d).unwrap(), "N");
        assert_eq!(render_str("{{#each xs}}[{{.}}:{{@index}}]{{/each}}", &d).unwrap(),
                   "[1:0][2:1]");
        // `if` di dalam `each`, dan penutup yang sepadan.
        assert_eq!(
            render_str("{{#each xs}}{{#if .}}{{.}}{{/if}}{{/each}}", &d).unwrap(), "12");
    }

    #[test]
    fn blok_tak_ditutup_ditolak_bukan_diam() {
        assert!(render_str("{{#if x}}halo", &obj(&[])).is_err());
        let v = obj(&[("v", Value::teks("<b>"))]);
        assert_eq!(render_str("a{{{ v }}}b{{{v}}}", &v).unwrap(), "a<b>b<b>");
        assert!(render_str("{{{ v }}", &v).is_err());
        assert!(render_str("halo {{x", &obj(&[])).is_err());
        assert!(render_str("{{/if}}", &obj(&[])).is_err());
    }

    #[test]
    fn pbkdf2_cocok_dengan_vektor_rfc6070_gaya_sha256() {
        // Vektor uji PBKDF2-HMAC-SHA256 yang dikenal luas (password "password",
        // salt "salt", 1 putaran, 32 byte).
        let h = pbkdf2(b"password", b"salt", 1, 32);
        let hex: String = h.iter().map(|b| format!("{:02x}", b)).collect();
        assert_eq!(hex, "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b");
    }

    #[test]
    fn sandi_diverifikasi_dan_garamnya_berbeda() {
        // Putaran kecil supaya tesnya tidak jadi tolok ukur.
        // `Value` tidak punya `PartialEq` — dibandingkan lewat isinya, bukan
        // lewat `assert_eq!`.
        fn teks(v: &Value) -> String { match v { Value::Str(s) => String::clone(&s.clone()), l => format!("{}", l) } }
        fn benar_bool(v: &Value) -> bool { matches!(v, Value::Bool(true)) }

        let a = password_hash(&[Value::teks("rahasia"), Value::Int(1000)]).unwrap();
        let b = password_hash(&[Value::teks("rahasia"), Value::Int(1000)]).unwrap();
        assert_ne!(teks(&a), teks(&b),
            "dua hash sandi yang sama identik — garamnya tidak dipakai");
        let sa = teks(&a);
        assert!(benar_bool(&password_verify(
            &[Value::teks("rahasia"), Value::Str(std::sync::Arc::new(sa.clone()))]).unwrap()),
            "sandi yang benar tidak diterima");
        assert!(!benar_bool(&password_verify(
            &[Value::teks("salah"), Value::Str(std::sync::Arc::new(sa.clone()))]).unwrap()),
            "sandi yang salah diterima");
        // Hash yang bentuknya rusak menjawab false, bukan panik atau true.
        for rusak in ["", "bukan-hash", "pbkdf2$sha256$x$y$z", "pbkdf2$sha256$1000$!!$!!"] {
            assert!(!benar_bool(&password_verify(
                &[Value::teks("rahasia"), Value::teks(rusak)]).unwrap()),
                "hash rusak `{}` tidak menjawab false", rusak);
        }
    }

    #[test]
    fn sesi_menolak_muatan_yang_diubah() {
        let d = obj(&[("user", Value::teks("budi"))]);
        let rahasia = Value::teks("rahasia-yang-cukup-panjang");
        let Value::Str(t) = session_encode(&[d.clone(), rahasia.clone()]).unwrap() else { panic!() };
        // Yang utuh terbaca kembali.
        let ok = session_decode(&[Value::Str(t.clone()), rahasia.clone()]).unwrap();
        assert!(matches!(&ok, Value::Enum { variant, .. } if variant == "Ok"), "{:?}", ok);
        // Muatan yang diubah ditolak, walau bentuknya masih sah — juga cap waktunya.
        let bagian: Vec<&str> = t.split('.').collect();
        assert_eq!(bagian.len(), 3, "{}", t);
        let galat = |s: String, umur: Option<i128>| {
            let mut a = vec![Value::teks(s), rahasia.clone()];
            if let Some(u) = umur { a.push(Value::Int(u)); }
            match session_decode(&a).unwrap() { Value::Enum { variant, payload, .. } if variant == "Err" => format!("{:?}", payload), v => panic!("diterima: {:?}", v) }
        };
        galat(format!("{}.{}.{}", b64url(br#"{"user":"admin"}"#), bagian[1], bagian[2]), None);
        galat(format!("{}.{}.{}", bagian[0], "4000000000", bagian[2]), None);
        galat(format!("{}.{}", bagian[0], bagian[2]), None);
        // Sesi yang sah tapi lebih tua dari umurnya, atau bercap masa depan, ditolak menyebut sebabnya.
        let tua = |geser: i128| {
            let cap = crate::host::sejak_epoch().unwrap().as_secs() as i128 + geser;
            let isi = format!("{}.{}", bagian[0], cap);
            format!("{}.{}", isi, b64url(&hmac_sha256(b"rahasia-yang-cukup-panjang", isi.as_bytes())))
        };
        assert!(galat(tua(-100), Some(50)).contains("kedaluwarsa"));
        assert!(galat(tua(-(crate::web_inti::UMUR_SESI + 10)), None).contains("kedaluwarsa"));
        assert!(galat(tua(3600), None).contains("masa depan"));
        let ok = session_decode(&[Value::teks(tua(-100)), rahasia.clone(), Value::Int(200)]).unwrap();
        assert!(matches!(&ok, Value::Enum { variant, .. } if variant == "Ok"), "{:?}", ok);
        // Rahasia yang salah juga ditolak.
        let salah = session_decode(&[
            Value::Str(t), Value::teks("rahasia-lain-yang-panjang")]).unwrap();
        assert!(matches!(&salah, Value::Enum { variant, .. } if variant == "Err"), "{:?}", salah);
    }

    #[test]
    fn rahasia_pendek_ditolak() {
        let d = obj(&[]);
        assert!(session_encode(&[d, Value::teks("pendek")]).is_err());
    }
}
