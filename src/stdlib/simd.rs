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

/// Cuma di bawah `JRG_SIMD=1`: tanpa sakelar `f32x4(..)` tetap nama yang tidak dikenal.
pub fn register(vm: &mut Vm) {
    if !crate::simd::simd_sungguhan() { return; }
    for (n, f) in KONSTRUKTOR { vm.def(n, *f); }
    for (n, f) in METODE_FN { vm.def(n, *f); }
}
