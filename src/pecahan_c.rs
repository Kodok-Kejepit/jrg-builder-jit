//! Pintu Rust ke C pecahan yang sama dengan runtime LLVM (`src/llvm/ryu.c`, `pecahan.c`, `pecahan128.c`, dikompilasi
//! `build.rs` dengan nama `jrgc_*`). Satu definisi untuk tampil/urai `f128` di semua mesin; `f32`/`f64` acuannya tetap
//! `Display` Rust, C dibuktikan sama oleh `perkakas/pecahan/sapu_tampil.sh`.

extern "C" {
    fn jrgc_tampil_f64(v: f64, p: *mut u8) -> u64;
    fn jrgc_tampil_f32(v: f32, p: *mut u8) -> u64;
    fn jrgc_urai_f64(s: *const u8, n: u64, h: *mut f64) -> i32;
    fn jrgc_urai_f32(s: *const u8, n: u64, h: *mut f32) -> i32;
    fn jrgc_urai_f128(s: *const u8, n: u64, h: *mut u128) -> i32;
    fn jrgc_tampil_f128_p(bit: *const u128, p: *mut u8) -> u64;
}

/// Penyangga terbesar `jrgc_tampil_f128` (subnormal terkecil ditulis posisional: ±5 000 karakter).
const TAMPIL_F128_MAKS: usize = 5040;

fn teks(b: &[u8], n: u64) -> String {
    // C cuma menulis digit ASCII, tanda, titik, `NaN`/`inf`.
    String::from_utf8_lossy(&b[..n as usize]).into_owned()
}

pub fn tampil_f64(v: f64) -> String {
    let mut b = [0u8; 352];
    let n = unsafe { jrgc_tampil_f64(v, b.as_mut_ptr()) };
    teks(&b, n)
}

pub fn tampil_f32(v: f32) -> String {
    let mut b = [0u8; 64];
    let n = unsafe { jrgc_tampil_f32(v, b.as_mut_ptr()) };
    teks(&b, n)
}

/// Pola bit `f128` sebagai teks: bulat tepat + `.0`, selain itu digit terpendek yang bolak-balik.
pub fn tampil_f128(bit: u128) -> String {
    let mut b = vec![0u8; TAMPIL_F128_MAKS];
    let n = unsafe { jrgc_tampil_f128_p(&bit, b.as_mut_ptr()) };
    teks(&b, n)
}

/// Tata bahasa `str::parse::<f64>`; `None` = bukan bilangan.
pub fn urai_f64(t: &str) -> Option<f64> {
    let mut h = 0f64;
    (unsafe { jrgc_urai_f64(t.as_ptr(), t.len() as u64, &mut h) } == 0).then_some(h)
}

pub fn urai_f32(t: &str) -> Option<f32> {
    let mut h = 0f32;
    (unsafe { jrgc_urai_f32(t.as_ptr(), t.len() as u64, &mut h) } == 0).then_some(h)
}

/// Teks → pola bit `f128`, dibulatkan sekali ke terdekat-genap (tata bahasa sama dengan `urai_f64`).
pub fn urai_f128(t: &str) -> Option<u128> {
    let mut h = 0u128;
    (unsafe { jrgc_urai_f128(t.as_ptr(), t.len() as u64, &mut h) } == 0).then_some(h)
}

extern "C" {
    fn jrgc_f128_add_p(r: *mut u128, a: *const u128, b: *const u128);
    fn jrgc_f128_sub_p(r: *mut u128, a: *const u128, b: *const u128);
    fn jrgc_f128_mul_p(r: *mut u128, a: *const u128, b: *const u128);
    fn jrgc_f128_div_p(r: *mut u128, a: *const u128, b: *const u128);
    fn jrgc_f128_sqrt_p(r: *mut u128, a: *const u128);
    fn jrgc_f128_trunc_p(r: *mut u128, a: *const u128);
    fn jrgc_f128_floor_p(r: *mut u128, a: *const u128);
    fn jrgc_f128_ceil_p(r: *mut u128, a: *const u128);
    fn jrgc_f128_round_p(r: *mut u128, a: *const u128);
    fn jrgc_f128_banding_p(a: *const u128, b: *const u128) -> i32;
    fn jrgc_f128_dari_f64_p(r: *mut u128, d: f64);
    fn jrgc_f128_dari_f32_p(r: *mut u128, f: f32);
    fn jrgc_f128_dari_i128_p(r: *mut u128, v: *const i128);
    fn jrgc_f128_ke_f64_p(a: *const u128) -> f64;
    fn jrgc_f128_ke_f32_p(a: *const u128) -> f32;
    fn jrgc_f128_ke_i128_p(r: *mut i128, a: *const u128) -> i32;
    fn jrgc_desimal_f128_p(bit: *const u128, nd: i32, p: *mut u8) -> u64;
}

/// Operasi biner `f128` atas pola bit lewat C (ABI penunjuk, sama dengan LLVM): `+ - * /`.
pub fn f128_biner(op: char, a: u128, b: u128) -> u128 {
    let mut r = 0u128;
    unsafe {
        match op {
            '+' => jrgc_f128_add_p(&mut r, &a, &b),
            '-' => jrgc_f128_sub_p(&mut r, &a, &b),
            '*' => jrgc_f128_mul_p(&mut r, &a, &b),
            _ => jrgc_f128_div_p(&mut r, &a, &b),
        }
    }
    r
}

/// `math::` tepat satu argumen atas `f128` (`sqrt floor ceil round trunc`); `None` untuk nama lain.
pub fn f128_math1(nama: &str, a: u128) -> Option<u128> {
    let mut r = 0u128;
    unsafe {
        match nama {
            "sqrt" => jrgc_f128_sqrt_p(&mut r, &a),
            "floor" => jrgc_f128_floor_p(&mut r, &a),
            "ceil" => jrgc_f128_ceil_p(&mut r, &a),
            "round" => jrgc_f128_round_p(&mut r, &a),
            "trunc" => jrgc_f128_trunc_p(&mut r, &a),
            _ => return None,
        }
    }
    Some(r)
}

/// Urutan dua `f128`: -1, 0, 1, atau 2 kalau ada NaN.
pub fn f128_banding(a: u128, b: u128) -> i32 { unsafe { jrgc_f128_banding_p(&a, &b) } }

pub fn f128_dari_f64(d: f64) -> u128 { let mut r = 0; unsafe { jrgc_f128_dari_f64_p(&mut r, d) }; r }
pub fn f128_dari_f32(f: f32) -> u128 { let mut r = 0; unsafe { jrgc_f128_dari_f32_p(&mut r, f) }; r }
/// Bulat ke `f128`, dibulatkan ke terdekat-genap di atas 113 bit.
pub fn f128_dari_i128(v: i128) -> u128 { let mut r = 0; unsafe { jrgc_f128_dari_i128_p(&mut r, &v) }; r }
pub fn f128_ke_f64(a: u128) -> f64 { unsafe { jrgc_f128_ke_f64_p(&a) } }
pub fn f128_ke_f32(a: u128) -> f32 { unsafe { jrgc_f128_ke_f32_p(&a) } }
/// Dipotong ke arah nol; status 0 sah, 1 NaN, 2 tak hingga, 3 di luar 128 bit.
pub fn f128_ke_i128(a: u128) -> (i128, i32) {
    let mut r = 0i128;
    let s = unsafe { jrgc_f128_ke_i128_p(&mut r, &a) };
    (r, s)
}

/// `{:.N}` atas `f128`: nilai tepat dibulatkan setengah-genap (`jrg_desimal_f128_p`, N paling banyak 16 500).
/// Sesudah 16 500 desimal nilai tepatnya selalu nol, jadi sisanya ditempel (aturan runtime LLVM yang sama).
pub fn desimal_f128(bit: u128, n: usize) -> String {
    const N_MAKS: usize = 16_500;
    let mut b = vec![0u8; N_MAKS + 4940];
    let k = unsafe { jrgc_desimal_f128_p(&bit, n.min(N_MAKS) as i32, b.as_mut_ptr()) };
    let mut t = teks(&b, k);
    if t.contains('.') { for _ in N_MAKS..n { t.push('0'); } }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_pecahan_tertaut_dan_sama_dengan_acuan() {
        for v in [0.1, 1.0, -0.0, 1e23, 123456.789, 1.0 / 3.0, f64::NAN, f64::NEG_INFINITY, 5e-324] {
            let acuan = if v.fract() == 0.0 && v.is_finite() { format!("{:.1}", v) } else { format!("{}", v) };
            assert_eq!(tampil_f64(v), acuan);
        }
        assert_eq!(tampil_f32(0.1), "0.1");
        assert_eq!(urai_f64("  1"), None);
        assert_eq!(urai_f32("16777217"), Some(16777216.0));
        // pola bit dari `strtoflt128` libquadmath
        assert_eq!(urai_f128("0.1"), Some(0x3ffb999999999999999999999999999a));
        assert_eq!(urai_f128("1e4932"), Some(0x7ffeae596552b8fded99d037e3d04b75));
        assert_eq!(urai_f128("3.14159265358979323846264338327950288"), Some(0x4000921fb54442d18469898cc51701b8));
        assert_eq!(tampil_f128(0x3ffb999999999999999999999999999a), "0.1");
        assert_eq!(tampil_f128(0xc0004000000000000000000000000000), "-2.5");
        assert_eq!(tampil_f128(0x4000921fb54442d18469898cc51701b8), "3.1415926535897932384626433832795028");
        // `quadmath_snprintf("%.*Qf")`
        assert_eq!(desimal_f128(0x3ffb999999999999999999999999999a, 3), "0.100");
        assert_eq!(desimal_f128(0xc0004000000000000000000000000000, 0), "-2");
        assert_eq!(desimal_f128(0x3ffd5555555555555555555555555555, 40), "0.3333333333333333333333333333333333172839");
        assert_eq!(desimal_f128(0x7fff0000000000000000000000000000, 2), "inf");
    }
}
