//! `f128` di acuan (rencana pecahan P4.4): nilainya pola bit `u128`, tiap operasinya lewat C pecahan yang SAMA dengan
//! runtime LLVM (`pecahan_c`). Satu definisi aturan untuk interpreter dan VM; yang LLVM putuskan saat kompilasi
//! (`bit_bulat_tepat`, `pohon_pecahan_konstan`) juga dari sini. Rancangan: `dokumentasi/src/llvm/rencana-pecahan-simd.md`.

use crate::interpreter::konversi as k;
use crate::parser::{BinaryOp, Expr, LitKind, UnaryOp};
use crate::pecahan_c as c;
use std::cmp::Ordering;

pub const TANDA: u128 = 1 << 127;
const TAK_HINGGA: u128 = 0x7fff << 112;

pub fn tampil(a: u128) -> String { c::tampil_f128(a) }
pub fn neg(a: u128) -> u128 { a ^ TANDA }
pub fn abs(a: u128) -> u128 { a & !TANDA }
pub fn is_nan(a: u128) -> bool { a & !TANDA > TAK_HINGGA }
pub fn is_inf(a: u128) -> bool { a & !TANDA == TAK_HINGGA }

/// Kebenaran seperti pecahan lain: ±0 dan NaN salah.
pub fn benar(a: u128) -> bool { c::f128_banding(a, 0) & 1 != 0 }

/// Urutan nilai tepat; `None` kalau ada NaN.
pub fn urutan(a: u128, b: u128) -> Option<Ordering> {
    match c::f128_banding(a, b) { -1 => Some(Ordering::Less), 0 => Some(Ordering::Equal), 1 => Some(Ordering::Greater), _ => None }
}

pub fn sama(a: u128, b: u128) -> bool { c::f128_banding(a, b) == 0 }

/// Pola bit `f128` sebuah bulat yang TEPAT terwakili (bit pentingnya paling banyak 113); `None` kalau tidak.
pub fn bit_bulat_tepat(n: i128) -> Option<u128> {
    let m = n.unsigned_abs();
    if m == 0 { return Some(if n < 0 { TANDA } else { 0 }); }
    let puncak = 127 - m.leading_zeros();
    if puncak - m.trailing_zeros() >= 113 { return None; }
    let mantisa = if puncak <= 112 { m << (112 - puncak) } else { m >> (puncak - 112) } & ((1u128 << 112) - 1);
    Some(((n < 0) as u128) << 127 | ((16383 + puncak) as u128) << 112 | mantisa)
}

/// Bilangan yang bertemu `f128` di sebuah operator, dinaikkan (prinsip 4–5): pecahan tepat, bulat ke terdekat-genap.
pub enum Angka { Bulat(i128), Pecahan(f64), F32(f32), F128(u128) }

pub fn naik(a: Angka) -> u128 {
    match a {
        Angka::F128(x) => x,
        Angka::Pecahan(f) => c::f128_dari_f64(f),
        Angka::F32(f) => c::f128_dari_f32(f),
        Angka::Bulat(n) => bit_bulat_tepat(n).unwrap_or_else(|| c::f128_dari_i128(n)),
    }
}

/// Bulat di tempat beranotasi `f128`: diterima kalau TEPAT, selain itu gagal keras (keluarga kalimat `f32`).
pub fn bulat_tepat(n: i128) -> Result<u128, String> {
    bit_bulat_tepat(n).ok_or_else(|| k::pesan_bulat_tak_tepat(&n.to_string(), &tampil(c::f128_dari_i128(n)), "f128"))
}

/// Hasil operator biner atas dua `f128` yang sudah dinaikkan.
pub enum Hasil { F128(u128), Bool(bool) }

/// `+ - * /` dan bandingan; `%` dan `**` ditolak keras. `None` = operator yang bukan untuk pecahan (kalimat operator
/// biasa dari pemanggil, menyebut tipe aslinya).
pub fn biner(op: &BinaryOp, a: u128, b: u128) -> Option<Result<Hasil, String>> {
    let f = |o| Some(Ok(Hasil::F128(c::f128_biner(o, a, b))));
    let u = || c::f128_banding(a, b);
    match op {
        BinaryOp::Add => f('+'), BinaryOp::Sub => f('-'), BinaryOp::Mul => f('*'), BinaryOp::Div => f('/'),
        BinaryOp::Eq => Some(Ok(Hasil::Bool(u() == 0))),
        BinaryOp::Ne => Some(Ok(Hasil::Bool(u() != 0))),
        BinaryOp::Lt => Some(Ok(Hasil::Bool(u() == -1))),
        BinaryOp::Gt => Some(Ok(Hasil::Bool(u() == 1))),
        BinaryOp::Le => Some(Ok(Hasil::Bool(matches!(u(), -1 | 0)))),
        BinaryOp::Ge => Some(Ok(Hasil::Bool(matches!(u(), 0 | 1)))),
        BinaryOp::Rem => Some(Err(k::pesan_f128_belum("%"))),
        BinaryOp::Pow => Some(Err(k::pesan_f128_belum("**"))),
        _ => None,
    }
}

/// Literal pecahan ke `f128`, dibulatkan SEKALI dari teksnya (aturan L); literal sintetis tanpa teks dari nilainya.
pub fn dari_literal(v: f64, teks: Option<&str>) -> u128 {
    let t = teks.map(|t| t.replace('_', "")).unwrap_or_else(|| format!("{:e}", v));
    c::urai_f128(&t).unwrap_or_else(|| c::f128_dari_f64(v))
}

/// Ekspresi ini literal pecahan (boleh bertanda `-`)? Nilainya sebagai `f128` dari teks yang ditulis.
pub fn literal(e: &Expr) -> Option<u128> {
    match e {
        Expr::Literal(LitKind::Float(v, l), _) => Some(dari_literal(*v, l.teks.as_deref())),
        Expr::Unary { op: UnaryOp::Neg, expr, .. } => literal(expr).map(neg),
        _ => None,
    }
}

/// Aturan L ekspresi konstan: `Some(true)` kalau pohonnya cuma literal, `+ - * /`, prefiks `-` (kurung sudah
/// hilang di AST) DAN memuat literal pecahan; `Some(false)` kalau cuma literal bulat; `None` selain itu.
pub fn pohon_pecahan_konstan(e: &Expr) -> Option<bool> {
    match e {
        Expr::Literal(LitKind::Float(..), _) => Some(true),
        Expr::Literal(LitKind::Int(..), _) => Some(false),
        Expr::Unary { op: UnaryOp::Neg, expr, .. } => pohon_pecahan_konstan(expr),
        Expr::Binary { op: BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div, lhs, rhs, .. } =>
            Some(pohon_pecahan_konstan(lhs)? | pohon_pecahan_konstan(rhs)?),
        _ => None,
    }
}

/// Nilai ekspresi konstan di tempat `f128`: literal pecahan dari teksnya, sub-pohon bulat tetap aritmetika bulat
/// (`1.0 + 2 / 3` = `1.0`). `None` kalau bukan ekspresi konstan, atau sub-pohon bulatnya gagal (meluap, bagi nol) —
/// jalur biasa yang lalu melapor dengan kalimatnya sendiri.
pub fn nilai_konstan(e: &Expr) -> Option<u128> {
    if pohon_pecahan_konstan(e) != Some(true) { return None; }
    fn bulat(e: &Expr) -> Option<i128> {
        match e {
            Expr::Literal(LitKind::Int(n, _), _) => i128::try_from(*n).ok(),
            Expr::Unary { op: UnaryOp::Neg, expr, .. } => bulat(expr)?.checked_neg(),
            Expr::Binary { op, lhs, rhs, .. } => {
                let (a, b) = (bulat(lhs)?, bulat(rhs)?);
                match op {
                    BinaryOp::Add => a.checked_add(b), BinaryOp::Sub => a.checked_sub(b),
                    BinaryOp::Mul => a.checked_mul(b), _ => if b == 0 { None } else { a.checked_div(b) },
                }
            }
            _ => None,
        }
    }
    fn pecahan(e: &Expr) -> Option<u128> {
        match pohon_pecahan_konstan(e)? {
            false => Some(naik(Angka::Bulat(bulat(e)?))),
            true => match e {
                Expr::Literal(LitKind::Float(v, l), _) => Some(dari_literal(*v, l.teks.as_deref())),
                Expr::Unary { expr, .. } => pecahan(expr).map(neg),
                Expr::Binary { op, lhs, rhs, .. } => match biner(op, pecahan(lhs)?, pecahan(rhs)?)? {
                    Ok(Hasil::F128(x)) => Some(x),
                    _ => None,
                },
                _ => None,
            },
        }
    }
    pecahan(e)
}

/// Teks ke `f128` (`"0.1" as f128`): tata bahasa dan kalimat galatnya dari `teks_ke_float`, nilainya dibulatkan SEKALI.
pub fn dari_teks(s: &str) -> Result<u128, String> {
    let f = k::teks_ke_float(s)?;
    Ok(c::urai_f128(s.trim()).unwrap_or_else(|| c::f128_dari_f64(f)))
}

/// `f128 as <bulat>`: dipotong ke arah nol; NaN, tak hingga, di luar 128 bit dan di luar jangkauan sasaran ditolak
/// dengan kalimat konversi pecahan yang sama, menyebut tampilan `f128`-nya.
pub fn ke_bulat(a: u128, nama: &str, lebar: k::Lebar) -> Result<i128, String> {
    let (n, s) = c::f128_ke_i128(a);
    match s {
        1 => Err(k::pesan_nan(nama)),
        2 => Err(k::pesan_tak_hingga(&tampil(a), nama)),
        3 => Err(k::pesan_luar_128(&tampil(a), nama)),
        _ => k::cek_muat_asli(n, nama, lebar, || tampil(a)),
    }
}

pub fn ke_f64(a: u128) -> f64 { c::f128_ke_f64(a) }
pub fn ke_f32(a: u128) -> f32 { c::f128_ke_f32(a) }

/// `math::` satu argumen atas `f128`: yang tepat (`sqrt` dan pembulatan) lewat C, `abs` dari bit; transendental dan
/// sisanya ditolak keras — tidak pernah dihitung di `float` diam-diam.
pub fn math1(nama: &str, a: u128) -> Result<u128, String> {
    if nama == "abs" { return Ok(abs(a)); }
    c::f128_math1(nama, a).ok_or_else(|| k::pesan_f128_belum(&format!("math::{}", if nama == "log" { "ln" } else { nama })))
}

/// `math::min`/`max` atas dua `f128`: rumus acuan `a < b $ a : b` (NaN ikut apa adanya).
pub fn min_max(a: u128, b: u128, min: bool) -> u128 {
    if c::f128_banding(a, b) == if min { -1 } else { 1 } { a } else { b }
}

pub fn desimal(a: u128, n: usize) -> String { c::desimal_f128(a, n) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f128_acuan_sama_dengan_libquadmath() {
        let t = |s: &str| c::urai_f128(s).unwrap();
        let (a, b) = (t("0.1"), t("0.2"));
        assert_eq!(tampil(c::f128_biner('+', a, b)), "0.30000000000000000000000000000000004");
        assert_eq!(tampil(c::f128_biner('/', t("1"), t("3"))), "0.3333333333333333333333333333333333");
        assert_eq!(bit_bulat_tepat(3), Some(t("3")));
        assert!(bulat_tepat(100000000000000000000000000000000001).unwrap_err()
            .contains("terdekat `100000000000000000000000000000000000.0`"));
        assert_eq!(tampil(math1("sqrt", t("2")).unwrap()), "1.414213562373095048801688724209698");
        assert_eq!(tampil(math1("round", t("-0.5")).unwrap()), "-1.0");
        assert!(benar(a) && !benar(0) && !benar(TANDA) && !benar(c::f128_biner('/', 0, 0)));
        assert_eq!(urutan(a, b), Some(Ordering::Less));
        assert_eq!(desimal(t("0.3333333333333333333333333333333333"), 30), "0.333333333333333333333333333333");
    }
}
