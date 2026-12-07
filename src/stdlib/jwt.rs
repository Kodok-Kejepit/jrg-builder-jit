// src/stdlib/jwt.rs — `jwt::`: JSON Web Token HS256 (RFC 7519), tanpa dependensi.
// Satu algoritma yang dipatok, bukan dibaca dari token: `alg: none` dan alg confusion tidak punya pintu masuk.

use crate::interpreter::{err_value, ok_value, Value};
use crate::vm::vm::Vm;

pub use crate::web_inti::MIN_RAHASIA;

pub fn register(vm: &mut Vm) {
    vm.def("jwt::sign", |a| crate::stdlib::sistem::lewat_hasil(a, j_sign));
    vm.def("jwt::verify", |a| crate::stdlib::sistem::lewat_hasil(a, j_verify));
}

/// `jwt::sign(klaim, rahasia)` → `Result<string>`; klaim berisi struct/enum lewat penyandi JSON `jrgc`, tanda
/// tangannya tetap `web_inti::jwt_tanda`.
fn j_sign(a: &[Value]) -> Result<Value, String> {
    if let Some(r) = crate::dok::web::lewat_web("jwt::sign", a) { return r; }
    let klaim = a.first().ok_or("jwt::sign: argumen ke-1 wajib diisi")?;
    let Some(Value::Str(kunci)) = a.get(1) else { unreachable!("rahasia diperiksa web_inti") };
    Ok(match crate::dok::json::encode(klaim) {
        Ok(muatan) => ok_value(Value::teks(crate::web_inti::jwt_tanda(&muatan, kunci.as_bytes()))),
        Err(e) => err_value(format!("jwt::sign: {}", e)),
    })
}

/// `jwt::verify(token, rahasia)` → `Result<dict>`: tanda tangan, lalu `exp`/`nbf`; galat apa pun jadi `Err`.
fn j_verify(a: &[Value]) -> Result<Value, String> {
    crate::dok::web::lewat_web("jwt::verify", a).expect("bentuk apa pun dijawab web_inti")
}

#[cfg(test)]
mod tes {
    const K: &[u8] = b"rahasia-yang-panjangnya-32-byte!";
    const KEPALA: &str = r#"{"alg":"HS256","typ":"JWT"}"#;

    fn b64url(b: &[u8]) -> String { crate::kripto_inti::base64url_encode_bytes(b) }

    /// Teks muatan JSON kalau tokennya sah pada `kini`.
    fn periksa(token: &str, kunci: &[u8], kini: Option<i128>) -> Result<String, String> {
        let muatan = crate::web_inti::jwt_periksa(token, kunci, kini)?;
        crate::json_inti::tulis(&crate::json_inti::Json::Obj(muatan), None, 0)
    }

    fn token(kepala: &str, muatan: &str) -> String {
        let isi = format!("{}.{}", b64url(kepala.as_bytes()), b64url(muatan.as_bytes()));
        format!("{}.{}", isi, b64url(&crate::dok::crypto::hmac_sha256(K, isi.as_bytes())))
    }

    #[test]
    fn token_sah_dan_waktunya() {
        assert_eq!(periksa(&token(KEPALA, r#"{"sub":"a","exp":200}"#), K, Some(100)).unwrap(), r#"{"sub":"a","exp":200}"#);
        assert!(periksa(&token(KEPALA, r#"{"exp":100}"#), K, Some(100)).unwrap_err().contains("kedaluwarsa"));
        assert!(periksa(&token(KEPALA, r#"{"nbf":150}"#), K, Some(100)).unwrap_err().contains("belum berlaku"));
        assert!(periksa(&token(KEPALA, r#"{"exp":"besok"}"#), K, Some(100)).unwrap_err().contains("angka detik"));
        assert!(periksa(&token(KEPALA, r#"{"exp":200}"#), K, None).unwrap_err().contains("jam sistem"));
    }

    #[test]
    fn serangan_klasik_ditolak() {
        // `alg: none` tanpa tanda tangan, dan alg lain yang ditandatangani dengan rahasia yang sama.
        let none = format!("{}.{}.", b64url(br#"{"alg":"none"}"#), b64url(br#"{"admin":true}"#));
        assert!(periksa(&none, K, Some(0)).unwrap_err().contains("`none` ditolak"));
        assert!(periksa(&token(r#"{"alg":"HS512"}"#, "{}"), K, Some(0)).unwrap_err().contains("`HS512` ditolak"));
        assert!(periksa(&token(r#"{"alg":"RS256"}"#, "{}"), K, Some(0)).unwrap_err().contains("`RS256` ditolak"));
        // Muatan diganti, tanda tangan lama dipakai ulang.
        let asli = token(KEPALA, r#"{"admin":false}"#);
        let mut b: Vec<&str> = asli.split('.').collect();
        let palsu = b64url(br#"{"admin":true}"#);
        b[1] = &palsu;
        assert!(periksa(&b.join("."), K, Some(0)).unwrap_err().contains("tidak cocok"));
        // Kunci kembar: dua pembaca bisa memilih `admin` yang berbeda.
        assert!(periksa(&token(KEPALA, r#"{"admin":false,"admin":true}"#), K, Some(0)).unwrap_err().contains("dua kali"));
        // AGI-20261201-13: kepala raksasa berkunci unik (tanda tangan palsu) ditolak dalam waktu linear.
        let besar = format!("{{{}}}", (0..40_000).map(|i| format!("\"k{}\":0", i)).collect::<Vec<_>>().join(","));
        let mulai = std::time::Instant::now();
        assert!(periksa(&token(&besar, "{}"), K, Some(0)).is_err());
        assert!(mulai.elapsed() < std::time::Duration::from_secs(2), "kepala 40 ribu kunci: {:?}", mulai.elapsed());
        assert!(periksa(&token(r#"{"alg":"HS256","alg":"none"}"#, "{}"), K, Some(0)).unwrap_err().contains("dua kali"));
        assert!(periksa(&token(r#"{"alg":"HS256","crit":["x"]}"#, "{}"), K, Some(0)).unwrap_err().contains("crit"));
        // Ejaan kedua: padding dan alfabet base64 biasa.
        let t = token(KEPALA, "{}");
        assert!(periksa(&format!("{}=", t), K, Some(0)).is_err());
        assert!(periksa(&t.replace('-', "+"), K, Some(0)).is_err() || !t.contains('-'));
        assert!(periksa("a.b", K, Some(0)).unwrap_err().contains("tepat 3"));
    }
}
