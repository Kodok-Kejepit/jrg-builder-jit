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

/// Cuma di bawah `JRG_SIMD=1`: tanpa sakelar `f32x4(..)` tetap nama yang tidak dikenal.
pub fn register(vm: &mut Vm) {
    if !crate::simd::simd_sungguhan() { return; }
    for (n, f) in KONSTRUKTOR { vm.def(n, *f); }
}
