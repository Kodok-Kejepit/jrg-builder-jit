// src/stdlib/simd.rs — konstruktor vektor SIMD (P3a, `JRG_SIMD=1`): `f32x4(1.0, 2.0, 3.0, 4.0)` dst. Didaftarkan sekali
// sebagai stdlib VM; interpreter menjangkaunya lewat jembatan nilai (O(1), `Arc<Lajur>` yang sama).

use crate::simd::{Jenis, Lajur, Skalar};
use crate::vm::value::VmValue;
use crate::vm::Vm;

/// Satu nilai bahasa jadi skalar lajur; aturan tiap lajur di `Lajur::tulis`.
pub(crate) fn skalar(v: &VmValue) -> Result<Skalar, String> {
    Ok(match v {
        VmValue::F32(f) => Skalar::F32(*f),
        VmValue::Float(f) => Skalar::F64(*f),
        VmValue::Int(n) => Skalar::Bulat(*n),
        VmValue::Bool(b) => Skalar::Bool(*b),
        lain => return Err(format!("lajur vektor berisi angka, dapat `{}`", lain.type_name_penuh())),
    })
}

fn buat(nama: &str, a: &[VmValue]) -> Result<VmValue, String> {
    let jenis = Jenis::dari_nama(nama).expect("nama konstruktor terdaftar");
    let n = jenis.n as usize;
    if a.len() > n { return Err(crate::interpreter::arity::pesan_kebanyakan(nama, n, a.len())); }
    if a.len() < n { return Err(crate::interpreter::arity::pesan_kurang(nama, n, Some(n), a.len(), None)); }
    let mut l = Lajur::nol(jenis);
    for (i, x) in a.iter().enumerate() { l.tulis(i, skalar(x)?)?; }
    Ok(VmValue::Vektor(std::sync::Arc::new(std::sync::Mutex::new(l))))
}

macro_rules! konstruktor {
    ($($nama:literal => $f:ident),* $(,)?) => {
        $(fn $f(a: &[VmValue]) -> Result<VmValue, String> { buat($nama, a) })*
        /// Konstruktor yang bisa ditulis (penanda lahir dari bandingan per lajur, bukan dari konstruktor).
        pub const KONSTRUKTOR: &[(&str, crate::vm::value::VmNativeFn)] = &[$(($nama, $f)),*];
    };
}
konstruktor! {
    "f32x4" => f32x4, "f32x8" => f32x8, "f64x2" => f64x2, "f64x4" => f64x4,
    "i8x16" => i8x16, "i16x8" => i16x8, "i32x4" => i32x4, "i32x8" => i32x8, "i64x2" => i64x2, "i64x4" => i64x4,
    "u8x16" => u8x16, "u16x8" => u16x8, "u32x4" => u32x4, "u32x8" => u32x8, "u64x2" => u64x2,
}

/// Method vektor `v.m(..)` (P3b): `simd::m(v, ..)`, penerima di depan — satu definisi (`simd::metode`) dua mesin.
fn metode(nama: &str, a: &[VmValue]) -> Result<VmValue, String> {
    let Some(VmValue::Vektor(v)) = a.first() else {
        return Err(format!("`simd::{}` butuh vektor di argumen pertama", nama));
    };
    let v = v.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let isi: Vec<_> = a[1..].iter().map(|x| match x {
        VmValue::Vektor(w) => Ok(w.lock().unwrap_or_else(|p| p.into_inner()).clone()),
        lain => Err(skalar(lain)),
    }).collect();
    let mut operand = Vec::with_capacity(isi.len());
    for x in &isi {
        operand.push(match x {
            Ok(l) => crate::simd::Operand::Vek(l),
            Err(Ok(s)) => crate::simd::Operand::Skalar(*s),
            Err(Err(e)) => return Err(e.clone()),
        });
    }
    let hasil = crate::simd::metode(nama, &v, &operand).or_else(|| match crate::simd::METODE_P3C.contains(&nama) {
        true => crate::simd::metode_p3c(nama, &v, &operand),
        false => None,
    });
    match hasil {
        Some(Ok(crate::simd::MetodeHasil::Vektor(l))) => Ok(crate::vm::value::vektor_vm(l)),
        Some(Ok(crate::simd::MetodeHasil::Skalar(s))) => Ok(crate::vm::value::skalar_vm(s)),
        Some(Err(e)) => Err(e),
        None => Err(format!("`{}` tidak punya method `{}`", v.jenis.nama(), nama)),
    }
}

macro_rules! metode_simd {
    ($($nama:literal => $f:ident),* $(,)?) => {
        $(fn $f(a: &[VmValue]) -> Result<VmValue, String> { metode($nama, a) })*
        const METODE_FN: &[(&str, crate::vm::value::VmNativeFn)] = &[$((concat!("simd::", $nama), $f)),*];
    };
}
metode_simd! {
    "sum" => m_sum, "min_lane" => m_min_lane, "max_lane" => m_max_lane, "abs" => m_abs, "sqrt" => m_sqrt,
    "min" => m_min, "max" => m_max, "fma" => m_fma,
    "wrap_add" => m_wrap_add, "wrap_sub" => m_wrap_sub, "wrap_mul" => m_wrap_mul,
    "lanes_eq" => m_lanes_eq, "lanes_ne" => m_lanes_ne, "lanes_lt" => m_lanes_lt, "lanes_le" => m_lanes_le,
    "lanes_gt" => m_lanes_gt, "lanes_ge" => m_lanes_ge, "all" => m_all, "any" => m_any, "select" => m_select,
}

// ── P3-muat ───────────────────────────────────────────────────────────────────────────────────────────────

fn indeks_muat(apa: &str, v: &VmValue) -> Result<i128, String> {
    match v {
        VmValue::Int(n) => Ok(*n),
        lain => Err(format!("`{}`: indeks harus `int`, dapat `{}`", apa, lain.type_name_penuh())),
    }
}

/// `T::load(xs, i)` = `T(xs[i], .., xs[i+N-1])`, satu pemeriksaan rentang; tiap elemen lewat aturan lajur.
fn muat(nama: &str, a: &[VmValue]) -> Result<VmValue, String> {
    let jenis = Jenis::dari_nama(nama).expect("nama konstruktor terdaftar");
    let apa = format!("{}::load", nama);
    if a.len() != 2 { return Err(crate::interpreter::arity::pesan_kurang(&apa, 2, Some(2), a.len(), None)); }
    let VmValue::Array(xs) = &a[0] else {
        return Err(format!("`{}`: butuh larik, dapat `{}`", apa, a[0].type_name_penuh()));
    };
    let xs = xs.lock().unwrap_or_else(|p| p.into_inner());
    let i = crate::simd::rentang_muat(jenis, &apa, indeks_muat(&apa, &a[1])?, xs.len())?;
    let mut l = Lajur::nol(jenis);
    for k in 0..jenis.n as usize { l.tulis(k, skalar(&xs[i + k])?)?; }
    Ok(VmValue::Vektor(std::sync::Arc::new(std::sync::Mutex::new(l))))
}

macro_rules! muat_simd {
    ($($nama:literal => $f:ident),* $(,)?) => {
        $(fn $f(a: &[VmValue]) -> Result<VmValue, String> { muat($nama, a) })*
        const MUAT_FN: &[(&str, crate::vm::value::VmNativeFn)] = &[$((concat!($nama, "::load"), $f)),*];
    };
}
muat_simd! {
    "f32x4" => l_f32x4, "f32x8" => l_f32x8, "f64x2" => l_f64x2, "f64x4" => l_f64x4,
    "i8x16" => l_i8x16, "i16x8" => l_i16x8, "i32x4" => l_i32x4, "i32x8" => l_i32x8, "i64x2" => l_i64x2, "i64x4" => l_i64x4,
    "u8x16" => l_u8x16, "u16x8" => l_u16x8, "u32x4" => l_u32x4, "u32x8" => l_u32x8, "u64x2" => l_u64x2,
}

fn vektor_arg(apa: &str, a: &[VmValue]) -> Result<Lajur, String> {
    match a.first() {
        Some(VmValue::Vektor(v)) => Ok(v.lock().unwrap_or_else(|p| p.into_inner()).clone()),
        _ => Err(format!("`{}` butuh vektor di argumen pertama", apa)),
    }
}

/// `xs = v.store(xs, i)`: larik baru dengan `xs[i..i+N]` diganti lajur `v`. Larik milik tunggal (bentuk yang
/// memindah) ditulis di tempat, jadi pengulangan atas larik besar tetap linear.
fn simpan(a: &[VmValue]) -> Result<VmValue, String> {
    let v = vektor_arg("simd::store", a)?;
    if v.jenis.isi == crate::simd::Isi::Penanda { return Err(format!("`store` atas penanda `{}`", v.jenis.nama())); }
    let apa = format!("{}.store", v.jenis.nama());
    if a.len() != 3 {
        return Err(format!("method `store` `{}` butuh 2 argumen, dapat {}", v.jenis.nama(), a.len().saturating_sub(1)));
    }
    let VmValue::Array(xs) = &a[1] else {
        return Err(format!("`{}`: butuh larik, dapat `{}`", apa, a[1].type_name_penuh()));
    };
    let i = indeks_muat(&apa, &a[2])?;
    let tulis = |g: &mut [VmValue]| -> Result<(), String> {
        let i = crate::simd::rentang_muat(v.jenis, &apa, i, g.len())?;
        // Diperiksa semua dulu, baru ditulis: larik tidak pernah setengah tertimpa.
        let mut baru = Vec::with_capacity(v.jenis.n as usize);
        for k in 0..v.jenis.n as usize {
            let lama = skalar(&g[i + k]).ok().filter(|_| !matches!(g[i + k], VmValue::Bool(_)));
            baru.push(crate::simd::nilai_simpan(v.jenis, &apa, i + k, lama, &g[i + k].type_name_penuh(), v.baca(k))?);
        }
        for (k, s) in baru.into_iter().enumerate() { g[i + k] = crate::vm::value::skalar_vm(s); }
        Ok(())
    };
    // Milik tunggal (larik yang dipindah lewat `xs = v.store(xs, i)`): ditulis di tempat, seperti `dict::set`.
    if std::sync::Arc::strong_count(xs) == 1 {
        tulis(&mut xs.lock().unwrap_or_else(|p| p.into_inner()))?;
        return Ok(a[1].clone());
    }
    let mut salinan = xs.lock().unwrap_or_else(|p| p.into_inner()).to_vec();
    tulis(&mut salinan)?;
    Ok(VmValue::array(salinan))
}

/// `v.to_array()`: larik lajurnya.
fn ke_larik(a: &[VmValue]) -> Result<VmValue, String> {
    let v = vektor_arg("simd::to_array", a)?;
    if a.len() != 1 {
        return Err(format!("method `to_array` `{}` butuh 0 argumen, dapat {}", v.jenis.nama(), a.len() - 1));
    }
    Ok(VmValue::array((0..v.jenis.n as usize).map(|k| crate::vm::value::skalar_vm(v.baca(k))).collect()))
}

// ── P3d: splat, shuffle, from ──────────────────────────────────────────────────────────────────────────

fn vektor_vm(l: Lajur) -> VmValue { crate::vm::value::vektor_vm(l) }

/// `T::splat(x)`: satu skalar ke semua lajur (`simd::splat`).
fn sebar(nama: &str, a: &[VmValue]) -> Result<VmValue, String> {
    let jenis = Jenis::dari_nama(nama).expect("nama konstruktor terdaftar");
    let apa = format!("{}::splat", nama);
    if a.len() != 1 { return Err(crate::interpreter::arity::pesan_kurang(&apa, 1, Some(1), a.len(), None)); }
    Ok(vektor_vm(crate::simd::splat(jenis, skalar(&a[0])?)?))
}

/// `U::from(v)`: konversi antar-jenis per lajur lewat aturan skalar `as` (`simd::dari`).
fn ubah(nama: &str, a: &[VmValue]) -> Result<VmValue, String> {
    let jenis = Jenis::dari_nama(nama).expect("nama konstruktor terdaftar");
    let apa = format!("{}::from", nama);
    if a.len() != 1 { return Err(crate::interpreter::arity::pesan_kurang(&apa, 1, Some(1), a.len(), None)); }
    match &a[0] {
        VmValue::Vektor(v) => Ok(vektor_vm(crate::simd::dari(jenis, &v.lock().unwrap_or_else(|p| p.into_inner()))?)),
        lain => Err(format!("`{}`: butuh vektor, dapat `{}`", apa, lain.type_name_penuh())),
    }
}

macro_rules! p3d_simd {
    ($($nama:literal => $s:ident, $u:ident),* $(,)?) => {
        $(fn $s(a: &[VmValue]) -> Result<VmValue, String> { sebar($nama, a) }
          fn $u(a: &[VmValue]) -> Result<VmValue, String> { ubah($nama, a) })*
        const SPLAT_FN: &[(&str, crate::vm::value::VmNativeFn)] = &[$((concat!($nama, "::splat"), $s)),*];
        const FROM_FN: &[(&str, crate::vm::value::VmNativeFn)] = &[$((concat!($nama, "::from"), $u)),*];
    };
}
p3d_simd! {
    "f32x4" => s_f32x4, u_f32x4, "f32x8" => s_f32x8, u_f32x8, "f64x2" => s_f64x2, u_f64x2, "f64x4" => s_f64x4, u_f64x4,
    "i8x16" => s_i8x16, u_i8x16, "i16x8" => s_i16x8, u_i16x8, "i32x4" => s_i32x4, u_i32x4, "i32x8" => s_i32x8, u_i32x8,
    "i64x2" => s_i64x2, u_i64x2, "i64x4" => s_i64x4, u_i64x4, "u8x16" => s_u8x16, u_u8x16, "u16x8" => s_u16x8, u_u16x8,
    "u32x4" => s_u32x4, u_u32x4, "u32x8" => s_u32x8, u_u32x8, "u64x2" => s_u64x2, u_u64x2,
}

/// `v.shuffle(idx)` atas vektor (larik tetap ke `shuffle` acak lama): indeks dari larik apa pun, isinya diperiksa saat
/// jalan (`simd::shuffle`).
fn acak_lajur(a: &[VmValue]) -> Result<VmValue, String> {
    let v = vektor_arg("simd::shuffle", a)?;
    let apa = format!("{}.shuffle", v.jenis.nama());
    if a.len() != 2 {
        return Err(format!("method `shuffle` `{}` butuh 1 argumen, dapat {}", v.jenis.nama(), a.len() - 1));
    }
    let VmValue::Array(xs) = &a[1] else {
        return Err(format!("`{}`: butuh larik indeks, dapat `{}`", apa, a[1].type_name_penuh()));
    };
    let g = xs.lock().unwrap_or_else(|p| p.into_inner());
    let mut idx = Vec::with_capacity(g.len());
    for (k, x) in g.iter().enumerate() {
        match x {
            VmValue::Int(n) => idx.push(*n),
            lain => return Err(format!("`{}`: indeks ke-{} harus `int`, dapat `{}`", apa, k, lain.type_name_penuh())),
        }
    }
    Ok(vektor_vm(crate::simd::shuffle(&v, &idx)?))
}

/// Kecuali `JRG_SIMD=0` (bawaan nyala sejak 2026-12-11): dimatikan, `f32x4(..)` kembali nama yang tidak dikenal.
pub fn register(vm: &mut Vm) {
    if !crate::simd::simd_sungguhan() { return; }
    for (n, f) in KONSTRUKTOR { vm.def(n, *f); }
    for (n, f) in METODE_FN { vm.def(n, *f); }
    for (n, f) in MUAT_FN { vm.def(n, *f); }
    vm.def("simd::store", simpan);
    vm.def("simd::to_array", ke_larik);
    for (n, f) in SPLAT_FN { vm.def(n, *f); }
    for (n, f) in FROM_FN { vm.def(n, *f); }
    vm.def("simd::shuffle", acak_lajur);
}
