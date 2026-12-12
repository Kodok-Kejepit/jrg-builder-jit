// src/web_inti.rs — `jwt::` dan `dok::` web yang murni (sandi, CSRF, sesi, loloskan HTML) atas `NilaiK`, tanpa `std`.
// SALINAN PERSISNYA di `runtime/src/web_inti.rs`, dijaga tes. Jam dan sumber acak dititipkan lewat `Lingkungan`;
// bentuk yang butuh penyandi `jrgc` (struct, enum, tuple di dalam klaim) dijawab `None` dan diserahkan ke sana.
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use crate::json_inti::{self, Json};
use crate::kripto_inti::{base64url_decode_str, base64url_encode_bytes, hmac_sha256, sama_waktu_tetap, sha256, HmacSha256};
use crate::nilai_k::{Keluar, NilaiK};

/// Nama yang dilayani inti ini, untuk jembatan mini dan codegen.
pub const NAMA: &[&str] = &["jwt::sign", "jwt::verify", "dok::escape_html", "dok::session_encode",
    "dok::session_decode", "dok::password_hash", "dok::password_verify", "dok::password_needs_rehash",
    "dok::csrf_token", "dok::csrf_verify"];

/// Apa yang disediakan mesinnya: detik Unix (`None` kalau jam tak terbaca) dan byte acak yang aman.
pub trait Lingkungan {
    fn detik(&self) -> Option<i128>;
    fn acak(&self, n: usize, siapa: &str) -> Result<Vec<u8>, String>;
}

/// RFC 7518 §3.2: kunci HMAC-SHA256 paling pendek 256 bit.
pub const MIN_RAHASIA: usize = 32;
/// Umur sesi bawaan `dok::session_decode`, dua minggu seperti Django; cap waktu ikut ditandatangani.
pub const UMUR_SESI: i128 = 14 * 24 * 3600;
/// Jumlah putaran PBKDF2 bawaan.
const PUTARAN_BAWAAN: u32 = 600_000;
/// Umur token CSRF bawaan: 12 jam.
const UMUR_CSRF: i128 = 43_200;
/// Jam yang maju sedikit dari jam penanda tangan tidak membuat token jadi tidak sah.
const SELISIH_JAM: i128 = 60;
const KEPALA_JWT: &str = r#"{"alg":"HS256","typ":"JWT"}"#;

/// Jalankan builtin bernama `nama`; `None` kalau bukan milik inti ini atau bentuk nilainya milik penyandi `jrgc`.
pub fn panggil(nama: &str, a: &[NilaiK], l: &dyn Lingkungan) -> Option<Result<Keluar, String>> {
    match nama {
        "jwt::sign" => jwt_sign(a),
        "jwt::verify" => Some(jwt_verify(a, l)),
        "dok::escape_html" => escape_html(a),
        "dok::session_encode" => session_encode(a, l),
        // `umur_detik` wadah yang salah disebut lewat penampil `jrgc`.
        "dok::session_decode" if matches!(a.get(2), Some(NilaiK::Larik { .. } | NilaiK::Tupel { .. }
            | NilaiK::Struktur { .. } | NilaiK::Kanvas(_) | NilaiK::Lain { .. })) => None,
        "dok::session_decode" => Some(session_decode(a, l)),
        "dok::password_hash" => Some(password_hash(a, l)),
        "dok::password_verify" => Some(password_verify(a)),
        "dok::password_needs_rehash" => Some(password_needs_rehash(a)),
        "dok::csrf_token" => Some(csrf_token(a, l)),
        "dok::csrf_verify" => Some(csrf_verify(a, l)),
        _ => None,
    }
}

/// Sama dengan `interpreter::pesan_arg_harus_teks` (dijaga tes, lewat salinannya di `form_inti`).
fn teks<'a>(v: Option<&'a NilaiK>, nama: &str, peran: &str) -> Result<&'a str, String> {
    match v {
        Some(NilaiK::Str(s)) => Ok(s),
        Some(lain) => Err(crate::form_inti::pesan_arg_harus_teks(nama, peran, &lain.nama_tipe())),
        None => Err(format!("{}: argumennya kurang", nama)),
    }
}

fn b64url(b: &[u8]) -> String { base64url_encode_bytes(b) }

fn detik(l: &dyn Lingkungan, nama: &str) -> Result<i128, String> {
    l.detik().ok_or_else(|| format!("{}: jam sistem tidak bisa dibaca, jadi umur token tidak bisa diperiksa", nama))
}

/// JSON sebuah nilai polos (skalar, larik, dict), byte-identik dengan `json::stringify`; `None` untuk bentuk lain.
pub fn json_polos(v: &NilaiK) -> Option<Result<String, String>> {
    fn ke(v: &NilaiK, dalam: usize) -> Option<Result<Json, String>> {
        if dalam > 256 { return None; }
        Some(Ok(match v {
            NilaiK::Nil | NilaiK::Unit => Json::Null,
            NilaiK::Bool(b) => Json::Bool(*b),
            NilaiK::Int(n) => Json::Int(*n),
            NilaiK::Float(f) if f.is_nan() || f.is_infinite() =>
                return Some(Err(json_inti::pesan_tak_bisa(&format!("{}", f), json_inti::JALAN_PECAHAN))),
            NilaiK::Float(f) => Json::Float(*f),
            NilaiK::Str(s) => Json::Str(s.clone()),
            NilaiK::Larik { isi, .. } => {
                let mut o = Vec::with_capacity(isi.len());
                for x in isi { match ke(x, dalam + 1)? { Ok(j) => o.push(j), Err(e) => return Some(Err(e)) } }
                Json::Arr(o)
            }
            NilaiK::Struktur { nama, field, .. } if nama == "dict" => {
                let mut urut: Vec<&(String, NilaiK)> = field.iter().collect();
                urut.sort_unstable_by(|a, b| a.0.cmp(&b.0));
                let mut o = Vec::with_capacity(urut.len());
                for (k, x) in urut { match ke(x, dalam + 1)? { Ok(j) => o.push((k.clone(), j)), Err(e) => return Some(Err(e)) } }
                Json::Obj(o)
            }
            _ => return None,
        }))
    }
    Some(match ke(v, 0)? {
        Err(e) => Err(e),
        Ok(j) => { let t = json_inti::tulis(&j, None, 0); json_inti::lepas(j); t }
    })
}

/// JSON yang diurai sebagai nilai, bentuk `dok::json::decode`: objek jadi struct `JsonObject`.
pub fn json_nilai(j: &Json) -> NilaiK {
    match j {
        Json::Null => NilaiK::Nil,
        Json::Bool(b) => NilaiK::Bool(*b),
        Json::Int(n) => NilaiK::Int(*n),
        Json::Float(f) => NilaiK::Float(*f),
        // Cuma dibuat penyandi; teksnya angka JSON sah.
        Json::Angka(t) => json_nilai(&json_inti::urai(t).expect("Json::Angka berisi angka JSON sah")),
        Json::Str(t) => NilaiK::Str(t.clone()),
        Json::Arr(a) => NilaiK::Larik { isi: a.iter().map(json_nilai).collect(), tampil: String::new() },
        Json::Obj(o) => NilaiK::Struktur {
            nama: "JsonObject".to_string(),
            field: o.iter().map(|(k, v)| (k.clone(), json_nilai(v))).collect(),
            tampil: String::new(),
        },
    }
}

fn galat(pesan: String) -> Keluar { Keluar::Err(NilaiK::Str(pesan)) }

// ── jwt:: (HS256, RFC 7519) ──

fn rahasia_jwt<'a>(a: &'a [NilaiK], nama: &str) -> Result<&'a str, String> {
    let r = match a.get(1) {
        Some(NilaiK::Str(s)) => s.as_str(),
        Some(lain) => return Err(format!("{}: argumen ke-2 harus string, dapat `{}`", nama, lain.nama_tipe())),
        None => return Err(format!("{}: argumen ke-2 wajib diisi", nama)),
    };
    if r.len() < MIN_RAHASIA {
        return Err(format!("{}: rahasianya {} byte, paling sedikit {} (256 bit, RFC 7518) — rahasia pendek bisa \
                            ditebak di luar jaringan dari satu token saja; buat dengan `crypto::random_hex(32)`",
                           nama, r.len(), MIN_RAHASIA));
    }
    Ok(r)
}

/// Token bertanda tangan atas muatan JSON yang sudah disandikan.
pub fn jwt_tanda(muatan: &str, kunci: &[u8]) -> String {
    let isi = format!("{}.{}", b64url(KEPALA_JWT.as_bytes()), b64url(muatan.as_bytes()));
    let tanda = hmac_sha256(kunci, isi.as_bytes());
    format!("{}.{}", isi, b64url(&tanda))
}

fn jwt_sign(a: &[NilaiK]) -> Option<Result<Keluar, String>> {
    let klaim = match a.first() {
        Some(v @ NilaiK::Struktur { nama, .. }) if nama == "dict" => v,
        Some(lain) => return Some(Err(format!("jwt::sign: argumen ke-1 harus dict klaim, dapat `{}`", lain.nama_tipe()))),
        None => return Some(Err("jwt::sign: argumen ke-1 wajib diisi".into())),
    };
    let kunci = match rahasia_jwt(a, "jwt::sign") { Ok(k) => k, Err(e) => return Some(Err(e)) };
    Some(Ok(match json_polos(klaim)? {
        Ok(muatan) => Keluar::Ok(NilaiK::Str(jwt_tanda(&muatan, kunci.as_bytes()))),
        Err(e) => galat(format!("jwt::sign: {}", e)),
    }))
}

/// Base64url ketat dengan kalimat milik `jwt::`.
fn b64url_ketat(s: &str, bagian: &str) -> Result<Vec<u8>, String> {
    if s.is_empty() { return Err(format!("{} token bukan base64url yang sah", bagian)); }
    base64url_decode_str(s).map_err(|e| if e.contains("bit sisa") {
        format!("{} token bukan base64url kanonik", bagian)
    } else {
        format!("{} token bukan base64url yang sah", bagian)
    })
}

/// Objek JSON tanpa kunci kembar (ditolak `json_inti::urai` sendiri, lewat himpunan — linear).
fn objek_json(teks: &[u8], bagian: &str) -> Result<Vec<(String, Json)>, String> {
    let s = core::str::from_utf8(teks).map_err(|_| format!("{} token bukan UTF-8", bagian))?;
    match json_inti::urai(s) {
        Ok(Json::Obj(isi)) => Ok(isi),
        Ok(lain) => { json_inti::lepas(lain); Err(format!("{} token bukan objek JSON", bagian)) }
        Err(e) => Err(format!("{} token bukan JSON yang sah: {}", bagian, e)),
    }
}

/// Inti pemeriksaan JWT: objek muatan kalau tokennya sah pada `kini` (detik Unix). Algoritmanya DIPATOK.
pub fn jwt_periksa(token: &str, kunci: &[u8], kini: Option<i128>) -> Result<Vec<(String, Json)>, String> {
    let bagian: Vec<&str> = token.split('.').collect();
    if bagian.len() != 3 {
        return Err(format!("token berisi {} bagian, JWT bertanda tangan punya tepat 3 (kepala.muatan.tanda)", bagian.len()));
    }
    let kepala = objek_json(&b64url_ketat(bagian[0], "kepala")?, "kepala")?;
    match kepala.iter().find(|(k, _)| k == "alg").map(|(_, v)| v) {
        Some(Json::Str(alg)) if alg == "HS256" => {}
        Some(Json::Str(alg)) =>
            return Err(format!("algoritma `{}` ditolak — `jwt::` cuma menerima HS256, dan tidak pernah memilih \
                                algoritma dari isi token (kelas `alg: none` dan alg confusion)", alg)),
        _ => return Err("kepala token tanpa `alg`".into()),
    }
    if kepala.iter().any(|(k, _)| k == "crit") {
        return Err("kepala token memuat `crit`, perluasan yang tidak dikenal `jwt::` (RFC 7515 §4.1.11)".into());
    }
    json_inti::lepas(Json::Obj(kepala));
    let tanda = b64url_ketat(bagian[2], "tanda tangan")?;
    let harus = hmac_sha256(kunci, format!("{}.{}", bagian[0], bagian[1]).as_bytes());
    if !sama_waktu_tetap(&harus, &tanda) {
        return Err("tanda tangan tidak cocok — isinya diubah, atau rahasianya bukan yang dipakai menandatangani".into());
    }
    let muatan = objek_json(&b64url_ketat(bagian[1], "muatan")?, "muatan")?;
    // Waktu: tanpa jam yang bisa dibaca, token berbatas waktu tidak bisa dinyatakan sah.
    for (klaim, kedaluwarsa) in [("exp", true), ("nbf", false)] {
        let Some((_, v)) = muatan.iter().find(|(k, _)| k == klaim) else { continue };
        let detik = match v {
            Json::Int(n) => *n,
            Json::Float(f) if f.is_finite() => {
                let t = *f as i128;
                if (t as f64) > *f { t - 1 } else { t }
            }
            _ => return Err(format!("klaim `{}` harus angka detik Unix", klaim)),
        };
        let kini = kini.ok_or("jam sistem tidak bisa dibaca, jadi token berbatas waktu tidak bisa diperiksa")?;
        if kedaluwarsa && kini >= detik { return Err(format!("token kedaluwarsa (exp {}, sekarang {})", detik, kini)); }
        if !kedaluwarsa && kini < detik { return Err(format!("token belum berlaku (nbf {}, sekarang {})", detik, kini)); }
    }
    Ok(muatan)
}

fn jwt_verify(a: &[NilaiK], l: &dyn Lingkungan) -> Result<Keluar, String> {
    let token = match a.first() {
        Some(NilaiK::Str(s)) => s.as_str(),
        Some(lain) => return Err(format!("jwt::verify: argumen ke-1 harus string, dapat `{}`", lain.nama_tipe())),
        None => return Err("jwt::verify: argumen ke-1 wajib diisi".into()),
    };
    let kunci = rahasia_jwt(a, "jwt::verify")?;
    Ok(match jwt_periksa(token, kunci.as_bytes(), l.detik()) {
        Ok(muatan) => {
            let j = Json::Obj(muatan);
            let n = json_nilai(&j);
            json_inti::lepas(j);
            Keluar::Ok(n)
        }
        Err(e) => galat(format!("jwt::verify: {}", e)),
    })
}

// ── sesi bertanda tangan ──

fn session_encode(a: &[NilaiK], l: &dyn Lingkungan) -> Option<Result<Keluar, String>> {
    let Some(data) = a.first() else { return Some(Err("dok::session_encode(data, rahasia)".into())) };
    let rahasia = match teks(a.get(1), "dok::session_encode", "rahasianya") { Ok(r) => r, Err(e) => return Some(Err(e)) };
    if rahasia.len() < 16 {
        return Some(Err("dok::session_encode: rahasianya minimal 16 karakter — kunci pendek \
                    bisa ditebak, dan tanda tangan yang bisa ditebak sama saja dengan \
                    tidak ada tanda tangan".to_string()));
    }
    let json = match json_polos(data)? { Ok(j) => j, Err(e) => return Some(Err(e)) };
    let kini = match detik(l, "dok::session_encode") { Ok(d) => d, Err(e) => return Some(Err(e)) };
    Some(Ok(Keluar::Nilai(NilaiK::Str(sesi_tanda(&json, rahasia, kini)))))
}

/// Sesi `muatan.capwaktu.tandatangan` atas JSON yang sudah disandikan.
pub fn sesi_tanda(json: &str, rahasia: &str, kini: i128) -> String {
    let bertanggal = format!("{}.{}", b64url(json.as_bytes()), kini);
    let mac = hmac_sha256(rahasia.as_bytes(), bertanggal.as_bytes());
    format!("{}.{}", bertanggal, b64url(&mac))
}

/// `dok::session_decode`: tanda tangan dulu, lalu umurnya (CWE-613), lalu JSON-nya.
fn session_decode(a: &[NilaiK], l: &dyn Lingkungan) -> Result<Keluar, String> {
    let sesi = teks(a.first(), "dok::session_decode", "teks sesinya")?;
    let rahasia = teks(a.get(1), "dok::session_decode", "rahasianya")?;
    let umur = match a.get(2) {
        None => UMUR_SESI,
        Some(NilaiK::Int(n)) if (1..=10 * 365 * 24 * 3600).contains(n) => *n,
        Some(lain) => return Err(format!("dok::session_decode: umur_detik harus bilangan bulat 1 sampai 315360000 \
                                          (sepuluh tahun), dapat {}", crate::kutip_inti::kutip(lain.tampil()))),
    };
    let Some((bertanggal, tanda)) = sesi.rsplit_once('.') else {
        return Ok(galat("sesi tidak berbentuk `muatan.capwaktu.tandatangan`".into()));
    };
    let harusnya = b64url(&hmac_sha256(rahasia.as_bytes(), bertanggal.as_bytes()));
    if !sama_waktu_tetap(harusnya.as_bytes(), tanda.as_bytes()) {
        return Ok(galat("tanda tangan sesi tidak cocok — isinya diubah, sesinya dari format lama tanpa cap \
                             waktu, atau rahasianya bukan yang dipakai waktu menandatangani".into()));
    }
    let Some((muatan, cap)) = bertanggal.rsplit_once('.') else {
        return Ok(galat("sesi tanpa cap waktu (format lama) — minta pemakainya masuk lagi".into()));
    };
    let Ok(dibuat) = cap.parse::<i128>() else { return Ok(galat("cap waktu sesi rusak".into())) };
    let kini = detik(l, "dok::session_decode")?;
    if dibuat > kini + 60 { return Ok(galat("cap waktu sesi di masa depan — jam pembuatnya salah, atau sesinya palsu".into())); }
    if kini - dibuat > umur {
        return Ok(galat(format!("sesi kedaluwarsa: dibuat {} detik lalu, batasnya {} detik — minta pemakainya \
                                     masuk lagi", kini - dibuat, umur)));
    }
    let byte = match base64url_decode_str(muatan) { Ok(b) => b, Err(e) => return Ok(galat(e)) };
    let json = match String::from_utf8(byte) {
        Ok(s) => s,
        Err(_) => return Ok(galat("muatan sesi bukan UTF-8".into())),
    };
    Ok(match json_inti::urai(&json) {
        Ok(j) => { let n = json_nilai(&j); json_inti::lepas(j); Keluar::Ok(n) }
        Err(e) => galat(format!("muatan sesi bukan JSON yang sah: {}", e)),
    })
}

// ── kata sandi ──

/// PBKDF2-HMAC-SHA256. Kunci HMAC di atas 64 byte diganti hash-nya SEKALI, bukan tiap putaran (kelas CVE-2013-1443).
pub fn pbkdf2(kata: &[u8], garam: &[u8], putaran: u32, panjang: usize) -> Vec<u8> {
    let ringkas;
    let kata = if kata.len() > 64 { ringkas = sha256(kata); &ringkas[..] } else { kata };
    let mac = HmacSha256::baru(kata);
    let mut keluar = Vec::with_capacity(panjang);
    let mut blok: u32 = 1;
    while keluar.len() < panjang {
        let mut pesan = garam.to_vec();
        pesan.extend_from_slice(&blok.to_be_bytes());
        let mut u = mac.tanda(&pesan);
        let mut t = u;
        for _ in 1..putaran {
            u = mac.tanda32(&u);
            for i in 0..32 { t[i] ^= u[i]; }
        }
        keluar.extend_from_slice(&t);
        blok += 1;
    }
    keluar.truncate(panjang);
    keluar
}

fn putaran_arg(v: Option<&NilaiK>, nama: &str, batas: &str) -> Result<u32, String> {
    match v {
        Some(NilaiK::Int(n)) if *n >= 1_000 && *n <= 10_000_000 => Ok(*n as u32),
        Some(NilaiK::Int(n)) => Err(format!("{}: putaran {} di luar 1000..10000000{}", nama, n, batas)),
        Some(lain) => Err(format!("{}: argumen ke-2 (putaran) harus bilangan bulat, dapat `{}`", nama, lain.nama_tipe())),
        None => Ok(PUTARAN_BAWAAN),
    }
}

fn password_hash(a: &[NilaiK], l: &dyn Lingkungan) -> Result<Keluar, String> {
    let kata = teks(a.first(), "dok::password_hash", "kata sandinya")?;
    let putaran = putaran_arg(a.get(1), "dok::password_hash", " — terlalu sedikit berarti \
             tidak melindungi, terlalu banyak berarti login yang menggantung")?;
    let garam = l.acak(16, "dok::password_hash")?;
    let hash = pbkdf2(kata.as_bytes(), &garam, putaran, 32);
    Ok(Keluar::Nilai(NilaiK::Str(format!("pbkdf2$sha256${}${}${}", putaran, b64url(&garam), b64url(&hash)))))
}

/// Bentuk yang `password_hash` tulis: garam 16 sampai 64 bita, hash 32 bita (AGI-20261119-40).
fn hash_sah(garam: &[u8], hash: &[u8]) -> bool { garam.len() >= 16 && garam.len() <= 64 && hash.len() == 32 }

/// `dok::password_verify` atas teks: hash yang bentuknya lain dari tulisan `password_hash` tidak pernah cocok.
pub fn sandi_cocok(kata: &str, simpan: &str) -> bool {
    let bagian: Vec<&str> = simpan.split('$').collect();
    if bagian.len() != 5 || bagian[0] != "pbkdf2" || bagian[1] != "sha256" { return false; }
    let Ok(putaran) = bagian[2].parse::<u32>() else { return false };
    if !(1_000..=10_000_000).contains(&putaran) { return false; }
    let (Ok(garam), Ok(harusnya)) = (base64url_decode_str(bagian[3]), base64url_decode_str(bagian[4])) else { return false };
    if !hash_sah(&garam, &harusnya) { return false; }
    sama_waktu_tetap(&pbkdf2(kata.as_bytes(), &garam, putaran, harusnya.len().max(1)), &harusnya)
}

fn password_verify(a: &[NilaiK]) -> Result<Keluar, String> {
    let kata = teks(a.first(), "dok::password_verify", "kata sandinya")?;
    let simpan = teks(a.get(1), "dok::password_verify", "hash-nya")?;
    Ok(Keluar::Nilai(NilaiK::Bool(sandi_cocok(kata, simpan))))
}

/// Putaran tersimpan lain dari sasaran (seperti PHP); hash yang tak terbaca juga `true`, karena tak akan pernah cocok.
fn password_needs_rehash(a: &[NilaiK]) -> Result<Keluar, String> {
    let simpan = teks(a.first(), "dok::password_needs_rehash", "hash-nya")?;
    let sasaran = putaran_arg(a.get(1), "dok::password_needs_rehash",
        ", batas yang sama dengan `dok::password_hash`")?;
    let bagian: Vec<&str> = simpan.split('$').collect();
    let bentuk = bagian.len() == 5 && matches!((base64url_decode_str(bagian[3]), base64url_decode_str(bagian[4])),
        (Ok(g), Ok(h)) if hash_sah(&g, &h));
    let tersimpan = (bentuk && bagian[0] == "pbkdf2" && bagian[1] == "sha256")
        .then(|| bagian[2].parse::<u32>().ok()).flatten();
    Ok(Keluar::Nilai(NilaiK::Bool(tersimpan != Some(sasaran))))
}

// ── CSRF ──

fn rahasia_csrf<'a>(v: Option<&'a NilaiK>, nama: &str) -> Result<&'a str, String> {
    let r = teks(v, nama, "rahasianya")?;
    if r.len() < MIN_RAHASIA {
        return Err(format!("{}: rahasianya {} byte, paling sedikit {} — rahasia pendek bisa ditebak dari satu \
                            token; buat dengan `crypto::random_hex(32)`", nama, r.len(), MIN_RAHASIA));
    }
    Ok(r)
}

fn ikatan_csrf<'a>(v: Option<&'a NilaiK>, nama: &str) -> Result<&'a str, String> {
    let i = teks(v, nama, "ikatannya (id sesi atau pengguna)")?;
    if i.is_empty() {
        return Err(format!("{}: ikatannya kosong — token yang tidak terikat ke sesi bisa diambil penyerang dari \
                            sesinya sendiri lalu dipakai atas nama korban; isi dengan id sesi", nama));
    }
    Ok(i)
}

/// Pesan yang ditandatangani: berawalan domain (bukan tanda sesi) dan panjang ikatan (tak ambigu).
pub fn mac_csrf(rahasia: &str, ikatan: &str, waktu: &str, acak: &str) -> String {
    let pesan = format!("jrg-csrf\0{}\0{}\0{}\0{}", ikatan.len(), ikatan, waktu, acak);
    b64url(&hmac_sha256(rahasia.as_bytes(), pesan.as_bytes()))
}

fn csrf_token(a: &[NilaiK], l: &dyn Lingkungan) -> Result<Keluar, String> {
    let rahasia = rahasia_csrf(a.first(), "dok::csrf_token")?;
    let ikatan = ikatan_csrf(a.get(1), "dok::csrf_token")?;
    let waktu = detik(l, "dok::csrf_token")?.to_string();
    let acak = b64url(&l.acak(16, "dok::csrf_token")?);
    let tanda = mac_csrf(rahasia, ikatan, &waktu, &acak);
    Ok(Keluar::Nilai(NilaiK::Str(format!("{}.{}.{}", waktu, acak, tanda))))
}

fn csrf_verify(a: &[NilaiK], l: &dyn Lingkungan) -> Result<Keluar, String> {
    let token = teks(a.first(), "dok::csrf_verify", "token-nya")?;
    let rahasia = rahasia_csrf(a.get(1), "dok::csrf_verify")?;
    let ikatan = ikatan_csrf(a.get(2), "dok::csrf_verify")?;
    let umur = match a.get(3) {
        None => UMUR_CSRF,
        Some(NilaiK::Int(n)) if (1..=31_536_000).contains(n) => *n,
        Some(NilaiK::Int(n)) => return Err(format!("dok::csrf_verify: umur {} detik di luar 1..31536000 (setahun)", n)),
        Some(lain) => return Err(format!("dok::csrf_verify: argumen ke-4 (umur dalam detik) harus bilangan bulat, \
                                          dapat `{}`", lain.nama_tipe())),
    };
    let kini = detik(l, "dok::csrf_verify")?;
    Ok(Keluar::Nilai(NilaiK::Bool(csrf_sah(token, rahasia, ikatan, umur, kini))))
}

/// Inti pemeriksaan CSRF: bentuknya, tanda tangannya (waktu-tetap), lalu umurnya.
pub fn csrf_sah(token: &str, rahasia: &str, ikatan: &str, umur: i128, kini: i128) -> bool {
    let bagian: Vec<&str> = token.split('.').collect();
    let [waktu, acak, tanda] = bagian[..] else { return false };
    // Satu ejaan per waktu: tanpa `+`, tanpa nol di depan.
    if waktu.is_empty() || waktu.len() > 12 || !waktu.bytes().all(|b| b.is_ascii_digit())
        || (waktu.len() > 1 && waktu.starts_with('0')) || acak.len() != 22 {
        return false;
    }
    if !sama_waktu_tetap(mac_csrf(rahasia, ikatan, waktu, acak).as_bytes(), tanda.as_bytes()) { return false; }
    let t: i128 = waktu.parse().unwrap_or(i128::MAX);
    t <= kini + SELISIH_JAM && kini - t <= umur
}

// ── HTML ──

/// Loloskan HTML: `& < > " '`.
pub fn loloskan_html(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            _ => o.push(c),
        }
    }
    o
}

/// Teks dan skalar dirender seperti `Display`; wadah butuh penampil `jrgc`, jadi diserahkan ke sana.
fn escape_html(a: &[NilaiK]) -> Option<Result<Keluar, String>> {
    let s = match a.first() {
        None => return Some(Err("dok::escape_html: argumennya kurang".into())),
        Some(v @ (NilaiK::Nil | NilaiK::Unit | NilaiK::Bool(_) | NilaiK::Int(_) | NilaiK::Float(_) | NilaiK::Str(_))) => v.tampil(),
        Some(_) => return None,
    };
    Some(Ok(Keluar::Nilai(NilaiK::Str(loloskan_html(&s)))))
}
