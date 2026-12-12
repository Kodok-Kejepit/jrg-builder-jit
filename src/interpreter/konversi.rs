// src/interpreter/konversi.rs — aturan konversi antar-tipe, satu definisi untuk
// `x as T`, `int()`/`uint()`/`float()`/`rune()` dan pintu parse, di dua mesin.

use crate::interpreter::Value;
use crate::parser::{PrimTy, TypeExpr, OwnershipQual};

/// Lebar bilangan bulat yang dituju sebuah konversi.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lebar { I8, I16, I32, I64, I128, U8, U16, U32, U64, U128 }

impl Lebar {
    pub fn jangkauan(self) -> (i128, i128) {
        match self {
            Lebar::I8   => (i8::MIN as i128, i8::MAX as i128),
            Lebar::I16  => (i16::MIN as i128, i16::MAX as i128),
            Lebar::I32  => (i32::MIN as i128, i32::MAX as i128),
            Lebar::I64  => (i64::MIN as i128, i64::MAX as i128),
            Lebar::I128 => (i128::MIN, i128::MAX),
            Lebar::U8   => (0, u8::MAX as i128),
            Lebar::U16  => (0, u16::MAX as i128),
            Lebar::U32  => (0, u32::MAX as i128),
            Lebar::U64  => (0, u64::MAX as i128),
            // Nilai JRG paling besar `i128::MAX`, jadi yang bisa dilanggar cuma tandanya.
            Lebar::U128 => (0, i128::MAX),
        }
    }

    pub fn bertanda(self) -> bool {
        matches!(self, Lebar::I8 | Lebar::I16 | Lebar::I32 | Lebar::I64 | Lebar::I128)
    }
}

/// Sasaran bilangan bulat: nama yang DITULIS pemakai plus lebarnya. `byte`
/// adalah bilangan 8 bit tak bertanda, sama dengan arti yang dipakai FFI.
pub const SASARAN_BULAT: [(&str, Lebar); 15] = [
    ("i8", Lebar::I8), ("i16", Lebar::I16), ("i32", Lebar::I32), ("i64", Lebar::I64),
    ("i128", Lebar::I128), ("int", Lebar::I128), ("isize", Lebar::I64),
    ("u8", Lebar::U8), ("byte", Lebar::U8), ("u16", Lebar::U16), ("u32", Lebar::U32),
    ("u64", Lebar::U64), ("usize", Lebar::U64), ("u128", Lebar::U128), ("uint", Lebar::U128),
];

/// Nomor sasaran di [`SASARAN_BULAT`]. VM membawa NOMOR ini ke builtin lebarnya,
/// supaya tiap cast tidak mencocokkan teks.
pub fn nomor_sasaran_bulat(p: &PrimTy) -> Option<usize> {
    Some(match p {
        PrimTy::I8 => 0, PrimTy::I16 => 1, PrimTy::I32 => 2, PrimTy::I64 => 3,
        PrimTy::I128 => 4, PrimTy::Int => 5, PrimTy::Isize => 6,
        PrimTy::U8 => 7, PrimTy::Byte => 8, PrimTy::U16 => 9, PrimTy::U32 => 10,
        PrimTy::U64 => 11, PrimTy::Usize => 12, PrimTy::U128 => 13, PrimTy::Uint => 14,
        _ => return None,
    })
}

pub fn sasaran_bulat(p: &PrimTy) -> Option<(&'static str, Lebar)> {
    nomor_sasaran_bulat(p).map(|i| SASARAN_BULAT[i])
}

/// Apakah `ty` sesuatu yang bisa dituju `as`. Ditanyakan PARSER, jadi ketiga
/// mesin menolak sisanya dengan satu kalimat sebelum programnya jalan.
pub fn sasaran_cast_sah(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Primitive(p) => !matches!(p, PrimTy::Unit | PrimTy::C64 | PrimTy::C128),
        TypeExpr::Pointer(_) => true,
        TypeExpr::Ownership(o) => matches!(o.qualifier, OwnershipQual::Raw),
        TypeExpr::Named(n) => crate::parser::prim_dari_nama(&n.name)
            .map_or(false, |p| !matches!(p, PrimTy::Unit)),
        _ => false,
    }
}

/// Nama-nama tipe dasar yang bisa dituju `as` — calon saran ejaan.
const NAMA_SASARAN: &[&str] = &[
    "int", "uint", "float", "bool", "string", "str", "rune", "byte",
    "i8", "i16", "i32", "i64", "i128", "isize",
    "u8", "u16", "u32", "u64", "u128", "usize", "f32", "f64", "f128",
];

/// Sakelar rencana pecahan P2: `f32` tertulis jadi `f32` sungguhan (bukan `float`) — SATU tempat untuk tiga mesin
/// (LLVM membacanya saat kompilasi, interpreter/VM saat jalan). NYALA sejak 2026-12-09; `JRG_F32=0` mematikannya untuk
/// mengukur (arti lama: `f32` = `float`).
pub fn f32_sungguhan() -> bool {
    static S: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("JRG_F32").map_or(true, |v| v != "0"))
}

static F128_MESIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Jalur native (`--emit-llvm`/`--emit-wasm`/`--bebas`/`--apk`) menyatakan diri SEBELUM mengurai: cuma ia yang punya
/// `f128` (P4.3). Interpreter dan VM tetap menolak dengan kalimat P0 sampai P4.4, alih-alih menghitungnya 64 bit.
pub fn izinkan_f128_mesin() { F128_MESIN.store(true, std::sync::atomic::Ordering::Relaxed) }

/// `f128` boleh ditulis: sakelar `JRG_F128=1` (mati bawaan sampai P4.5) DAN mesinnya punya `f128`.
pub fn f128_diterima() -> bool {
    static S: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("JRG_F128").is_ok_and(|v| v == "1"))
        && F128_MESIN.load(std::sync::atomic::Ordering::Relaxed) && f32_sungguhan()
}

/// `int` ke `f32`, dibulatkan ke terdekat (Prinsip 5) — sama dengan `sitofp … to float` di LLVM.
pub fn bulat_ke_f32(n: i128) -> f32 { n as f32 }

/// Aturan A (P1.0): pasangan bilangan yang memuat `f32`, sebagai `float` bernilai tepat, dan apakah hasil
/// aritmetikanya disempitkan lagi (`f32 op f32/int` → `f32`; `f32 op float` → `float`). `None` = bukan pasangan itu.
pub fn lebarkan_f32(a: &Value, b: &Value) -> Option<(Value, Value, bool)> {
    use Value::{F32, Float, Int};
    Some(match (a, b) {
        (F32(x), F32(y)) => (Float(*x as f64), Float(*y as f64), true),
        (F32(x), Int(n)) => (Float(*x as f64), Float(bulat_ke_f32(*n) as f64), true),
        (Int(n), F32(y)) => (Float(bulat_ke_f32(*n) as f64), Float(*y as f64), true),
        (F32(x), Float(y)) => (Float(*x as f64), Float(*y), false),
        (Float(x), F32(y)) => (Float(*x), Float(*y as f64), false),
        _ => return None,
    })
}

/// Pasangan bilangan yang memuat `f128` sebagai dua pola bit `f128` (prinsip 4–5: pecahan tepat, bulat ke terdekat);
/// `None` kalau salah satu sisi bukan bilangan. Satu definisi untuk operator, bandingan, urutan dan kesamaan.
pub fn pasangan_f128(a: &Value, b: &Value) -> Option<(u128, u128)> {
    use crate::f128::{naik, Angka};
    let angka = |v: &Value| Some(match v {
        Value::F128(x) => Angka::F128(*x),
        Value::Float(f) => Angka::Pecahan(*f),
        Value::F32(f) => Angka::F32(*f),
        Value::Int(n) => Angka::Bulat(*n),
        _ => return None,
    });
    Some((naik(angka(a)?), naik(angka(b)?)))
}

/// Teks ke `f32` (`"0.1" as f32`): aturan dan kalimat teks yang sah dari `teks_ke_float`, nilainya dibulatkan SEKALI
/// dari teks desimalnya (bukan lewat `f64`).
pub fn teks_ke_f32(s: &str) -> Result<f32, String> {
    let f = teks_ke_float(s)?;
    Ok(pecahan32_dari_teks(s.trim()).unwrap_or(f as f32))
}

/// Aturan L (P1.0): ekspresi ini literal pecahan (boleh bertanda `-`)? Nilainya sebagai `f32`, dibulatkan SEKALI dari
/// teks yang ditulis (literal sintetis tanpa teks: dari nilainya). Satu definisi untuk interpreter dan kompilator VM.
pub fn literal_f32(e: &crate::parser::Expr) -> Option<f32> {
    use crate::parser::{Expr, LitKind, UnaryOp};
    match e {
        Expr::Literal(LitKind::Float(v, l), _) =>
            Some(l.teks.as_deref().and_then(pecahan32_dari_teks).unwrap_or(*v as f32)),
        Expr::Unary { op: UnaryOp::Neg, expr, .. } => literal_f32(expr).map(|f| -f),
        _ => None,
    }
}

/// Literal pecahan sebuah POLA sebagai `f32`, dibulatkan sekali dari teksnya (aturan L untuk pola: pola literal
/// adalah uji `==`, jadi literal yang berpasangan dengan nilai `f32` ikut aturan L).
pub fn lit_f32(lit: &crate::parser::LitKind) -> Option<f32> {
    match lit {
        crate::parser::LitKind::Float(v, l) => Some(l.teks.as_deref().and_then(pecahan32_dari_teks).unwrap_or(*v as f32)),
        _ => None,
    }
}

/// Anotasi ini memuat `f32` di kedalaman mana pun? Penentu murah sebelum `sempitkan` (titik N, P1.0).
/// Juga `float`/`f64`: tempat beranotasi pecahan 64 bit MELEBARKAN `f32` (keputusan Agus 2026-12-09, pilihan 1).
pub fn memuat_f32(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Primitive(PrimTy::F32 | PrimTy::F64 | PrimTy::F128) => true,
        TypeExpr::Named(n) => (matches!(n.name.as_str(), "f32" | "float" | "f64" | "f128") && n.args.is_empty())
            || n.args.iter().any(memuat_f32),
        TypeExpr::Array(a) => memuat_f32(&a.elem),
        TypeExpr::Slice(s) => memuat_f32(&s.elem),
        TypeExpr::Tuple(ts) => ts.iter().any(memuat_f32),
        _ => false,
    }
}

/// Anotasi `float`/`f64` (titik N arah lebar: `f32` jadi `float`, bulat TIDAK disentuh — KEPUTUSAN-1).
pub fn anotasi_float(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Primitive(PrimTy::F64))
        || matches!(ty, TypeExpr::Named(n) if matches!(n.name.as_str(), "float" | "f64") && n.args.is_empty())
}

pub fn anotasi_f128(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Primitive(PrimTy::F128)) || matches!(ty, TypeExpr::Named(n) if n.name == "f128" && n.args.is_empty())
}

/// `f128` tidak pernah disempitkan diam-diam ke tempat pecahan yang lebih sempit (`float`, `f32`): digitnya hilang
/// tanpa terbaca dari sumber. Jalan keluarnya konversi tertulis.
pub fn pesan_f128_menyempit(ke: &str) -> String {
    format!("nilai `f128` masuk ke tempat yang bertipe `{}` — pecahan 128 bit tidak disempitkan diam-diam\n  \
             bantuan: tulis `x as {}` kalau pembulatan memang dimaui", ke, ke)
}

pub fn anotasi_f32(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Primitive(PrimTy::F32)) || matches!(ty, TypeExpr::Named(n) if n.name == "f32" && n.args.is_empty())
}

/// Anotasi NILAI `dict<K, V>` (atau `dict<V>`), kalau `ty` dict.
pub fn nilai_dict(ty: &TypeExpr) -> Option<&TypeExpr> {
    match ty {
        TypeExpr::Named(n) if n.name == "dict" && !n.args.is_empty() => n.args.last(),
        _ => None,
    }
}

/// Elemen anotasi larik/slice, kalau `ty` salah satunya.
pub fn elemen_anotasi(ty: &TypeExpr) -> Option<&TypeExpr> {
    match ty { TypeExpr::Array(a) => Some(&a.elem), TypeExpr::Slice(s) => Some(&s.elem), _ => None }
}

/// Titik N1–N5 (P1.0): nilai yang ditulis ke tempat beranotasi `ty` diubah ke bentuk anotasinya, per elemen
/// (`[]f32`, `[N]f32`, tuple, `Option<f32>`). Pecahan dan bulat ke `f32` dibulatkan; jenis lain TIDAK disentuh.
pub fn sempitkan(v: Value, ty: &TypeExpr) -> Result<Value, String> {
    if anotasi_float(ty) {
        return match v {
            Value::F32(f) => Ok(Value::Float(f as f64)),
            Value::F128(_) => Err(pesan_f128_menyempit("float")),
            lain => Ok(lain),
        };
    }
    if anotasi_f128(ty) {
        return Ok(match v {
            Value::Float(f) => Value::F128(crate::f128::naik(crate::f128::Angka::Pecahan(f))),
            Value::F32(f) => Value::F128(crate::f128::naik(crate::f128::Angka::F32(f))),
            Value::Int(n) => Value::F128(crate::f128::bulat_tepat(n)?),
            lain => lain,
        });
    }
    if anotasi_f32(ty) {
        return Ok(match v {
            Value::F128(_) => return Err(pesan_f128_menyempit("f32")),
            Value::Float(f) => Value::F32(f as f32),
            Value::Int(n) => Value::F32(bulat_tepat_f32(n)?),
            lain => lain,
        });
    }
    if let Some(e) = elemen_anotasi(ty) {
        return Ok(match v {
            Value::Array(mut isi) if memuat_f32(e) => {
                for x in isi.iter_mut() { *x = sempitkan(std::mem::replace(x, Value::Nil), e)?; }
                Value::Array(isi)
            }
            lain => lain,
        });
    }
    if let Some(e) = nilai_dict(ty).filter(|e| memuat_f32(e)) {
        return Ok(match v {
            Value::Struct { name, mut fields } if name == crate::interpreter::builtin::dict::DICT_TYPE_NAME => {
                for x in fields.values_mut() { *x = sempitkan(std::mem::replace(x, Value::Nil), e)?; }
                Value::Struct { name, fields }
            }
            lain => lain,
        });
    }
    Ok(match (v, ty) {
        (Value::Tuple(mut isi), TypeExpr::Tuple(ts)) if isi.len() == ts.len() => {
            for (x, t) in isi.iter_mut().zip(ts) { *x = sempitkan(std::mem::replace(x, Value::Nil), t)?; }
            Value::Tuple(isi)
        }
        (Value::Enum { type_name, variant, payload: Some(p) }, TypeExpr::Named(n))
            if n.name == "Option" && n.args.len() == 1 && variant == "Some" =>
            Value::Enum { type_name, variant, payload: Some(Box::new(sempitkan(*p, &n.args[0])?)) },
        (lain, _) => lain,
    })
}

/// Bulat di titik N bertipe `f32` (keputusan Agus 2026-12-08): diterima kalau TEPAT di `f32`, selain itu gagal keras
/// dengan `pesan_bulat_tak_tepat_f32`. Satu definisi untuk interpreter dan VM.
pub fn bulat_tepat_f32(n: i128) -> Result<f32, String> {
    let f = bulat_ke_f32(n);
    let tepat = f.is_finite() && f as i128 == n;
    if tepat { Ok(f) } else { Err(pesan_bulat_tak_tepat_f32(&n.to_string(), &crate::json_inti::tampil_f32(f))) }
}

/// `sempitkan` atas nilai ekspresi `e`: literal pecahan (juga di dalam literal larik/tuple) dibulatkan dari TEKSNYA
/// (aturan L), sisanya lewat `sempitkan`.
pub fn sempitkan_ekspr(e: &crate::parser::Expr, v: Value, ty: &TypeExpr) -> Result<Value, String> {
    use crate::parser::Expr;
    if anotasi_f32(ty) {
        if let Some(f) = literal_f32(e) { return Ok(Value::F32(f)); }
    }
    // Aturan L ekspresi konstan (keputusan Agus 2026-12-12): `1.0 / 3.0` di tempat `f128` dihitung di `f128`.
    if anotasi_f128(ty) {
        if let Some(f) = crate::f128::nilai_konstan(e) { return Ok(Value::F128(f)); }
    }
    Ok(match (e, v) {
        (Expr::Array { elems, .. }, Value::Array(mut isi)) if elemen_anotasi(ty).is_some() && elems.len() == isi.len() => {
            let t = elemen_anotasi(ty).unwrap();
            for (x, ex) in isi.iter_mut().zip(elems) { *x = sempitkan_ekspr(ex, std::mem::replace(x, Value::Nil), t)?; }
            Value::Array(isi)
        }
        (Expr::Tuple { elems, .. }, Value::Tuple(mut isi)) if matches!(ty, TypeExpr::Tuple(ts) if ts.len() == elems.len())
            && elems.len() == isi.len() => {
            let TypeExpr::Tuple(ts) = ty else { unreachable!() };
            for ((x, ex), t) in isi.iter_mut().zip(elems).zip(ts) { *x = sempitkan_ekspr(ex, std::mem::replace(x, Value::Nil), t)?; }
            Value::Tuple(isi)
        }
        (_, v) => return sempitkan(v, ty),
    })
}

/// N1–N5 di interpreter: disempitkan hanya kalau sakelar nyala DAN anotasinya memuat `f32` — selain itu nilai apa adanya.
pub fn sempit_bila(e: &crate::parser::Expr, v: Value, ty: Option<&TypeExpr>) -> Result<Value, String> {
    match ty {
        Some(t) if f32_sungguhan() && memuat_f32(t) => sempitkan_ekspr(e, v, t),
        _ => Ok(v),
    }
}

/// Bentuk N3/N4 sebuah fungsi untuk `JrgFunction::bentuk_f32`: `None` kecuali sakelar nyala dan ada anotasi `f32`.
pub fn bentuk_f32(fd: &crate::parser::FnDecl)
    -> Option<std::sync::Arc<(Vec<Option<TypeExpr>>, Option<TypeExpr>)>> {
    bentuk_f32_dari(&fd.params, fd.ret_type.as_ref())
}

/// Seperti `bentuk_f32`, dari parameter dan anotasi kembalian lepas (closure).
pub fn bentuk_f32_dari(ps: &[crate::parser::FnParam], ret: Option<&TypeExpr>)
    -> Option<std::sync::Arc<(Vec<Option<TypeExpr>>, Option<TypeExpr>)>> {
    if !f32_sungguhan() { return None; }
    let params: Vec<Option<TypeExpr>> = ps.iter().map(|p| memuat_f32(&p.ty).then(|| p.ty.clone())).collect();
    let ret = ret.filter(|t| memuat_f32(t)).cloned();
    (params.iter().any(|p| p.is_some()) || ret.is_some()).then(|| std::sync::Arc::new((params, ret)))
}

/// `f32` sebagai `float` bernilai tepat; nilai lain apa adanya (banding, kesamaan, urutan — nilai tepat, P1.0 M).
pub fn f32_ke_float(v: &Value) -> Value {
    match v { Value::F32(f) => Value::Float(*f as f64), lain => lain.clone() }
}

/// Bilangan bulat di titik N bertipe `f32` yang tidak terwakili tepat (keputusan Agus 2026-12-08): gagal keras, satu
/// kalimat untuk tiga mesin. `hasil` = tampilan `f32` terdekatnya (`16777216.0`).
pub fn pesan_bulat_tak_tepat_f32(nilai: &str, hasil: &str) -> String { pesan_bulat_tak_tepat(nilai, hasil, "f32") }

/// Keluarga `pesan_bulat_tak_tepat_f32` per lebar pecahan (`f32`, `f128`): satu kalimat, nama tipenya parameter.
pub fn pesan_bulat_tak_tepat(nilai: &str, hasil: &str, tipe: &str) -> String {
    format!("bilangan bulat `{}` tidak terwakili tepat di `{}` (terdekat `{}`) — tempat bertipe `{}` tidak \
             membulatkan bilangan bulat diam-diam\n  bantuan: tulis `x as {}` kalau pembulatan memang dimaui",
            nilai, tipe, hasil, tipe, tipe)
}

/// Operasi atau tempat yang `f128`-nya belum dipasang (P4.3): ditolak keras, tidak pernah dihitung lewat `float`.
pub fn pesan_f128_belum(apa: &str) -> String {
    format!("`{}` belum ada untuk `f128` — menghitungnya lewat `float` 64 bit diam-diam akan memberi digit yang salah\n  \
             bantuan: tulis `x as float` kalau 53 bit cukup", apa)
}

/// Literal pecahan ke `f32`, dibulatkan SEKALI dari teks desimalnya (`parse::<f32>` membulatkan tepat ke terdekat).
/// Lewat `f64` dulu kadang beda satu ulp — tes `f32_dari_teks_bukan_lewat_f64`. Satu definisi untuk tiga mesin.
pub fn pecahan32_dari_teks(teks: &str) -> Option<f32> { teks.parse::<f32>().ok() }

/// `f128` ditolak PARSER di posisi tipe mana pun sampai pecahan 128 bit dipasang (rencana pecahan, P0): dulu ketiga
/// mesin menghitungnya diam-diam sebagai `float` 64 bit, jadi digit sesudah ke-16 salah tanpa pesan.
pub fn pesan_f128_belum_ada() -> String {
    "tipe `f128` belum ada — pecahan 128 bit belum dipasang di mesin mana pun, dan menghitungnya sebagai \
     `float` 64 bit diam-diam memberi digit yang salah\n  \
     bantuan: pakai `float` (pecahan 64 bit) untuk sekarang".to_string()
}

pub fn pesan_sasaran_cast_tak_sah(nama: &str) -> String {
    // `5 as itn` salah ketik, bukan niat membangun tipe lain.
    let saran = crate::diag::saran_nama_terdekat(nama, NAMA_SASARAN.iter().copied())
        .map(|s| format!(" — maksudnya `{}`?", s)).unwrap_or_default();
    format!(
        "cast ke `{}` tidak didukung{}. `as` cuma untuk tipe dasar (int/uint dan \
         lebarnya, float/f32/f64, bool, string, rune/byte) dan tipe pointer; untuk \
         membangun nilai bertipe lain, panggil konstruktornya (mis. `Titik {{ x: 1 }}`), \
         jangan pakai `as`",
        nama, saran
    )
}

fn tulis_pecahan(f: f64) -> String { Value::Float(f).to_string() }

// Kalimat-kalimatnya dibangun fungsi yang menerima `asli` sebagai TEKS, jadi
// backend LLVM bisa memanggilnya saat kompilasi dengan penanda di tempat nilai
// lalu menyisipkan nilainya saat jalan — teksnya tetap satu definisi.

/// Angka yang tidak muat di `lebar`; `negatif` memilih kalimat tanda.
pub fn pesan_tak_muat(asli: &str, nama: &str, lebar: Lebar, negatif: bool) -> String {
    let (lo, hi) = lebar.jangkauan();
    if negatif && !lebar.bertanda() {
        return format!(
            "`{}` tidak muat di `{}` — angka negatif tidak punya padanan di tipe tak bertanda",
            asli, nama);
    }
    let jalan = if lebar.bertanda() { String::new() } else {
        format!(". Kalau yang dimaksud bit terbawahnya, tulis `x & {}`", hi)
    };
    format!(
        "`{}` tidak muat di `{}` — jangkauannya {} sampai {}, dan angkanya tidak \
         dipotong diam-diam{}", asli, nama, lo, hi, jalan)
}

/// Nilai `asal` (`float`/`bool`) di tempat yang butuh `sasaran` bulat, tanpa `as` yang
/// ditulis: acuan tidak pernah memotongnya diam-diam, jadi backend LLVM juga tidak.
pub fn pesan_tanpa_potong_diam(asal: &str, sasaran: &str) -> String {
    format!("nilai `{}` tidak bisa dipakai sebagai `{}` tanpa ditulis — JRG tidak pernah \
             memotong pecahan atau membaca `bool` sebagai angka diam-diam\n\
             bantuan: tulis `x as {}` kalau memang itu yang dimaksud", asal, sasaran, sasaran)
}

pub fn pesan_nan(nama: &str) -> String {
    format!(
        "`NaN` tidak bisa jadi `{}` — NaN memang bukan angka, jadi tidak ada \
         bilangan bulat yang mewakilinya", nama)
}

pub fn pesan_tak_hingga(asli: &str, nama: &str) -> String {
    format!("`{}` tidak bisa jadi `{}` — tak hingga tidak muat di bilangan bulat mana pun",
        asli, nama)
}

pub fn pesan_luar_128(asli: &str, nama: &str) -> String {
    format!(
        "`{}` tidak muat di `{}` — di luar jangkauan integer 128 bit, dan angkanya \
         tidak dijepit diam-diam ke batas", asli, nama)
}

pub fn pesan_bukan_kode_rune(asli: &str) -> String {
    format!(
        "`{}` bukan kode karakter Unicode yang sah, jadi tidak bisa jadi `rune` — \
         yang sah 0 sampai 1114111 (0x10FFFF), kecuali 55296 sampai 57343 \
         (0xD800–0xDFFF, separuh pasangan surrogate UTF-16)", asli)
}

/// Kenapa sebuah teks gagal jadi bilangan bulat. `Pecahan` dipisah karena
/// jalan keluarnya beda per pintu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GagalTeksBulat { Kosong, Luar128, BukanBulat, Pecahan }

/// Kenapa sebuah teks gagal jadi pecahan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GagalTeksPecahan { Kosong, BukanAngka }

fn sebab_teks_bulat(g: GagalTeksBulat, t: &str) -> String {
    match g {
        GagalTeksBulat::Kosong => "teks kosong bukan bilangan bulat".to_string(),
        GagalTeksBulat::Luar128 => format!("teks `{}` di luar jangkauan integer 128 bit", crate::kutip_inti::kutip(t)),
        GagalTeksBulat::BukanBulat | GagalTeksBulat::Pecahan =>
            format!("teks `{}` bukan bilangan bulat", crate::kutip_inti::kutip(t)),
    }
}

fn sebab_teks_pecahan(g: GagalTeksPecahan, t: &str) -> String {
    match g {
        GagalTeksPecahan::Kosong => "teks kosong bukan angka".to_string(),
        GagalTeksPecahan::BukanAngka => format!("teks `{}` bukan angka", crate::kutip_inti::kutip(t)),
    }
}

/// `"x" as T` dan `int("x")` yang gagal; `t` teks yang sudah di-trim.
pub fn pesan_teks_jadi_bulat(g: GagalTeksBulat, t: &str, nama: &str) -> String {
    format!("{}, jadi tidak bisa jadi `{}`{}", sebab_teks_bulat(g, t), nama,
        if g == GagalTeksBulat::Pecahan {
            " — kalau pecahannya memang dimaksud, jadikan `float` dulu \
             (`x as float as int` memotongnya ke arah nol)"
        } else { "" })
}

pub fn pesan_teks_jadi_pecahan(g: GagalTeksPecahan, t: &str) -> String {
    format!("{}, jadi tidak bisa jadi `float`", sebab_teks_pecahan(g, t))
}

/// Pintu parse (`str::to_int`) atas teks yang gagal.
pub fn pesan_parse_teks_bulat(pintu: &str, g: GagalTeksBulat, t: &str) -> String {
    format!("{}: {}{}", pintu, sebab_teks_bulat(g, t),
        if g == GagalTeksBulat::Pecahan {
            " — kalau pecahannya memang dimaksud, pakai `str::to_float`"
        } else { "" })
}

pub fn pesan_parse_teks_pecahan(pintu: &str, g: GagalTeksPecahan, t: &str) -> String {
    format!("{}: {}", pintu, sebab_teks_pecahan(g, t))
}

/// Pintu parse atas nilai yang bukan teks.
pub fn pesan_parse_butuh_teks(pintu: &str, tipe: &str) -> String {
    let jalan = if tipe == "float" {
        " — untuk memotong pecahan jadi bilangan bulat tulis `x as int`"
    } else { "" };
    format!("{}: butuh teks, dapat `{}`{}", pintu, tipe, jalan)
}

/// Apakah `n` muat di `lebar`.
pub fn cek_muat(n: i128, nama: &str, lebar: Lebar) -> Result<i128, String> {
    cek_muat_asli(n, nama, lebar, || n.to_string())
}

/// Sama, dengan `asli` — nilai sebelum dikonversi (`-5.9`, bukan `-5`) — yang
/// baru ditulis kalau memang gagal, jadi jalur yang muat tidak mengalokasi.
pub fn cek_muat_asli(n: i128, nama: &str, lebar: Lebar, asli: impl FnOnce() -> String)
    -> Result<i128, String>
{
    let (lo, hi) = lebar.jangkauan();
    if n < lo || n > hi {
        return Err(pesan_tak_muat(&asli(), nama, lebar, n < 0));
    }
    Ok(n)
}

/// Pecahan → bilangan bulat, dipotong ke arah nol. NaN, tak hingga dan yang di
/// luar jangkauan DITOLAK — dijepit ke batas berarti angka yang tidak ada
/// hubungannya dengan nilai aslinya.
pub fn float_ke_bulat(f: f64, nama: &str, lebar: Lebar) -> Result<i128, String> {
    if f.is_nan() { return Err(pesan_nan(nama)); }
    if f.is_infinite() { return Err(pesan_tak_hingga(&tulis_pecahan(f), nama)); }
    // Dibandingkan sebagai float: `i128::MAX as f64` membulat ke ATAS.
    const BATAS_ATAS: f64 = 170141183460469231731687303715884105727.0;
    const BATAS_BAWAH: f64 = -170141183460469231731687303715884105728.0;
    let t = f.trunc();
    if t >= BATAS_ATAS || t < BATAS_BAWAH {
        return Err(pesan_luar_128(&tulis_pecahan(f), nama));
    }
    cek_muat_asli(t as i128, nama, lebar, || tulis_pecahan(f))
}

/// Teks → bilangan bulat, untuk `"12" as int` dan `int("12")`.
pub fn teks_ke_bulat(s: &str, nama: &str, lebar: Lebar) -> Result<i128, String> {
    match bulat_dari_teks(s) {
        Ok(n) => cek_muat_asli(n, nama, lebar, || format!("\"{}\"", s.trim())),
        Err(g) => Err(pesan_teks_jadi_bulat(g, s.trim(), nama)),
    }
}

/// Teks → pecahan, untuk `"1.5" as float` dan `float("1.5")`.
pub fn teks_ke_float(s: &str) -> Result<f64, String> {
    float_dari_teks(s).map_err(|g| pesan_teks_jadi_pecahan(g, s.trim()))
}

/// Satu definisi "teks apa yang sah jadi bilangan bulat", dipakai juga runtime
/// LLVM lewat kode gagalnya (lihat `GagalTeksBulat`).
pub fn bulat_dari_teks(s: &str) -> Result<i128, GagalTeksBulat> {
    use std::num::IntErrorKind;
    let t = s.trim();
    t.parse::<i128>().map_err(|e| match e.kind() {
        IntErrorKind::Empty => GagalTeksBulat::Kosong,
        // Rust melapor luapan begitu digitnya kepanjangan, sebelum sampai ke huruf: `777…7x` bukan bilangan.
        IntErrorKind::PosOverflow | IntErrorKind::NegOverflow if semua_digit(t) => GagalTeksBulat::Luar128,
        _ if t.parse::<f64>().is_ok() => GagalTeksBulat::Pecahan,
        _ => GagalTeksBulat::BukanBulat,
    })
}

fn semua_digit(t: &str) -> bool {
    t.strip_prefix(['+', '-']).unwrap_or(t).bytes().all(|b| b.is_ascii_digit())
}

fn float_dari_teks(s: &str) -> Result<f64, GagalTeksPecahan> {
    let t = s.trim();
    if t.is_empty() { return Err(GagalTeksPecahan::Kosong); }
    t.parse::<f64>().map_err(|_| GagalTeksPecahan::BukanAngka)
}

/// Bilangan bulat → `rune`. Yang bukan kode karakter Unicode ditolak; dulu
/// semuanya diam-diam jadi karakter NUL.
pub fn kode_ke_rune(n: i128) -> Result<char, String> {
    u32::try_from(n).ok().and_then(char::from_u32)
        .ok_or_else(|| pesan_bukan_kode_rune(&n.to_string()))
}

/// Alamat untuk cast ke tipe pointer: 0 berarti `nil`.
pub fn alamat_dari_bulat(n: i128) -> Result<Option<usize>, String> {
    let n = cek_muat(n, "pointer", Lebar::U64)?;
    Ok(if n == 0 { None } else { Some(n as usize) })
}

/// `nil` ke sasaran angka.
pub fn pesan_nil_jadi(nama: &str) -> String {
    format!(
        "`nil` tidak bisa jadi `{}` — `nil` bukan angka. Kalau maksudnya pakai 0 \
         sebagai cadangan, tulis itu eksplisit di program", nama)
}

/// Tipe yang memang tidak punya konversi ke sasarannya.
pub fn pesan_tak_bisa_jadi(tipe: &str, nama: &str) -> String {
    let jalan = match (tipe, nama) {
        ("string", "rune") => " — satu karakter dari sebuah teks diambil dengan `str::chars(s)[i]`",
        ("float", "rune")  => " — kode karakter harus bilangan bulat, jadi tulis `x as int as rune`",
        _ => "",
    };
    format!("`{}` tidak bisa jadi `{}`{}", tipe, nama, jalan)
}

/// Pintu parse (`str::to_int`, alias `parse_int`, dan `.to_int()`): teks
/// diurai, bilangan bulat dijawab dirinya, sisanya ditolak — termasuk pecahan,
/// yang dulu dipotong diam-diam sementara teksnya sendiri ditolak.
pub fn parse_bulat(nama: &str, v: &Value) -> Result<i128, String> {
    match v {
        Value::Str(s) => bulat_dari_teks(s)
            .map_err(|g| pesan_parse_teks_bulat(nama, g, s.trim())),
        Value::Int(n) => Ok(*n),
        lain => Err(pesan_parse_butuh_teks(nama, &lain.type_name())),
    }
}

/// Pintu parse untuk pecahan (`str::to_float`, alias `parse_float`, `.to_float()`).
pub fn parse_float(nama: &str, v: &Value) -> Result<f64, String> {
    match v {
        Value::Str(s) => float_dari_teks(s)
            .map_err(|g| pesan_parse_teks_pecahan(nama, g, s.trim())),
        Value::Float(f) => Ok(*f),
        Value::Int(n) => Ok(*n as f64),
        lain => Err(pesan_parse_butuh_teks(nama, &lain.type_name())),
    }
}

#[cfg(test)]
mod tes {
    use super::*;

    /// Desimal sedikit di atas titik tengah dua `f32` (1 dan 1 + 2^-23): langsung ke `f32` naik, lewat `f64` jatuh
    /// tepat di titik tengah lalu dibulatkan ke genap (turun). Ini sebabnya literal membawa teksnya.
    #[test]
    fn f32_dari_teks_bukan_lewat_f64() {
        let t = "1.0000000596046447753906250001";
        let langsung = pecahan32_dari_teks(t).unwrap();
        let lewat = t.parse::<f64>().unwrap() as f32;
        assert_eq!(langsung, 1.0 + f32::EPSILON);
        assert_eq!(lewat, 1.0);
        assert_eq!(pecahan32_dari_teks("-0.1"), Some(-0.1f32));
        assert_eq!(pecahan32_dari_teks("1e40"), Some(f32::INFINITY));
    }

    /// Tabel nomor dan pemetaannya dua daftar; yang menjaga keduanya tetap
    /// sepakat adalah nama yang ditulis parser untuk tipe yang sama.
    #[test]
    fn nomor_sasaran_menunjuk_nama_yang_ditulis() {
        use PrimTy::*;
        for p in [I8, I16, I32, I64, I128, Int, Isize, U8, Byte, U16, U32, U64, Usize, U128, Uint] {
            let (nama, _) = sasaran_bulat(&p).expect("sasaran bilangan bulat");
            assert_eq!(nama, crate::parser::nama_tipe(&TypeExpr::Primitive(p)));
        }
    }
}

/// Aturan L di luar jalur panas (bingkai `eval_expr` tidak membesar): literal pecahan yang berpasangan dengan nilai
/// `f32` dibulatkan dari teksnya ke `f32`. Cuma dipanggil untuk operator yang punya literal pecahan.
#[cold]
#[inline(never)]
pub fn aturan_l(lhs: &crate::parser::Expr, rhs: &crate::parser::Expr, lv: &mut Value, rv: &mut Value) {
    if let Value::F128(_) = lv {
        if let Some(f) = crate::f128::literal(rhs) { *rv = Value::F128(f); }
        return;
    } else if let Value::F128(_) = rv {
        if let Some(f) = crate::f128::literal(lhs) { *lv = Value::F128(f); }
        return;
    }
    if let Value::F32(_) = lv {
        if !matches!(rv, Value::F32(_)) {
            if let Some(f) = literal_f32(rhs) { *rv = Value::F32(f); }
        }
    } else if let Value::F32(_) = rv {
        if let Some(f) = literal_f32(lhs) { *lv = Value::F32(f); }
    }
}

/// N3 di luar jalur panas: parameter beranotasi `f32` yang sudah terikat di scope teratas menyempit.
#[cold]
#[inline(never)]
pub fn sempit_param(b: &(Vec<Option<TypeExpr>>, Option<TypeExpr>), params: &[String], env: &mut crate::interpreter::Env)
    -> Result<(), String> {
    for (i, name) in params.iter().enumerate() {
        if let (Some(Some(t)), Some(v)) = (b.0.get(i), env.get(name)) {
            env.define_ulang(name, sempitkan(v, t)?);
        }
    }
    Ok(())
}

/// N4 di luar jalur panas: kembalian beranotasi `f32` menyempit di tempat.
#[cold]
#[inline(never)]
pub fn sempit_kembali(b: &(Vec<Option<TypeExpr>>, Option<TypeExpr>), r: &mut crate::interpreter::EvalResult) {
    if let (Some(t), Ok(v)) = (b.1.as_ref(), &mut *r) {
        match sempitkan(std::mem::replace(v, Value::Nil), t) {
            Ok(x) => *v = x,
            Err(m) => *r = Err(crate::interpreter::Signal::RuntimeError(crate::interpreter::RuntimeError::new(m))),
        }
    }
}

/// N3: argumen yang DITULIS sebagai literal pecahan untuk parameter beranotasi `f32` dibulatkan sekali dari teksnya
/// (bukan lewat `f64`), satu aturan dengan N1 dan LLVM. Dipanggil cuma untuk fungsi yang punya anotasi `f32`.
#[cold]
#[inline(never)]
pub fn literal_argumen(b: &(Vec<Option<TypeExpr>>, Option<TypeExpr>), args: &[crate::parser::Expr], av: &mut [Value]) {
    for (i, (e, v)) in args.iter().zip(av.iter_mut()).enumerate() {
        if let Some(Some(t)) = b.0.get(i) {
            if anotasi_f32(t) {
                if let Some(f) = literal_f32(e) { *v = Value::F32(f); }
            }
        }
    }
}

/// N5 untuk VM: field beranotasi `f32` per nama struct (sudah diratakan dengan leluhurnya), registri PROSES — dibaca
/// `Vm::set_field` lewat `ada_struct_f32` (satu baca atom) sebelum menyentuh tabelnya.
static ADA_STRUCT_F32: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn tabel_struct_f32() -> &'static std::sync::Mutex<std::collections::HashMap<String, Vec<(String, TypeExpr)>>> {
    static T: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, Vec<(String, TypeExpr)>>>> =
        std::sync::OnceLock::new();
    T.get_or_init(Default::default)
}
#[inline]
pub fn ada_struct_f32() -> bool { ADA_STRUCT_F32.load(std::sync::atomic::Ordering::Relaxed) }
pub fn daftar_struct_f32(nama: &str, field: Vec<(String, TypeExpr)>) {
    if field.is_empty() { return; }
    tabel_struct_f32().lock().unwrap_or_else(|p| p.into_inner()).insert(nama.to_string(), field);
    ADA_STRUCT_F32.store(true, std::sync::atomic::Ordering::Relaxed);
}
/// Anotasi `f32` field `field` struct `nama`, dari registri proses.
#[cold]
#[inline(never)]
pub fn tipe_field_struct_f32(nama: &str, field: &str) -> Option<TypeExpr> {
    tabel_struct_f32().lock().unwrap_or_else(|p| p.into_inner()).get(nama)?
        .iter().find(|(f, _)| f == field).map(|(_, t)| t.clone())
}

/// N5 payload: anotasi `f32` per varian enum (`"E::V"`) — payload tuple per posisi dan field varian ber-field —
/// registri PROSES yang sama untuk interpreter dan VM, diisi saat enum didaftarkan di bawah `JRG_F32=1`.
static ADA_VARIAN_F32: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
type TabelVarian = std::collections::HashMap<String, (Vec<Option<TypeExpr>>, Vec<(String, TypeExpr)>)>;
fn tabel_varian_f32() -> &'static std::sync::Mutex<TabelVarian> {
    static T: std::sync::OnceLock<std::sync::Mutex<TabelVarian>> = std::sync::OnceLock::new();
    T.get_or_init(Default::default)
}
#[inline]
pub fn ada_varian_f32() -> bool { ADA_VARIAN_F32.load(std::sync::atomic::Ordering::Relaxed) }
/// Daftarkan varian-varian `ed` yang payload/field-nya memuat `f32` (tanpa sakelar: tidak ada apa pun).
pub fn daftar_enum_f32(ed: &crate::parser::EnumDecl) {
    if !f32_sungguhan() { return; }
    use crate::parser::EnumVariantKind as K;
    for v in &ed.variants {
        let (tup, fld): (Vec<Option<TypeExpr>>, Vec<(String, TypeExpr)>) = match &v.kind {
            K::Tuple(ts) => (ts.iter().map(|t| memuat_f32(t).then(|| t.clone())).collect(), Vec::new()),
            K::Struct(fs) => (Vec::new(), fs.iter().filter(|f| memuat_f32(&f.ty)).map(|f| (f.name.clone(), f.ty.clone())).collect()),
            K::Unit => continue,
        };
        if tup.iter().all(|t| t.is_none()) && fld.is_empty() { continue; }
        tabel_varian_f32().lock().unwrap_or_else(|p| p.into_inner()).insert(format!("{}::{}", ed.name, v.name), (tup, fld));
        ADA_VARIAN_F32.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}
/// Anotasi payload ke-`i` varian `kunci` (`"E::V"`), kalau memuat `f32`.
#[cold]
#[inline(never)]
pub fn tipe_payload_f32(kunci: &str, i: usize) -> Option<TypeExpr> {
    tabel_varian_f32().lock().unwrap_or_else(|p| p.into_inner()).get(kunci)?.0.get(i)?.clone()
}
/// Anotasi field `field` varian ber-field `kunci`, kalau memuat `f32`.
#[cold]
#[inline(never)]
pub fn tipe_field_varian_f32(kunci: &str, field: &str) -> Option<TypeExpr> {
    tabel_varian_f32().lock().unwrap_or_else(|p| p.into_inner()).get(kunci)?
        .1.iter().find(|(f, _)| f == field).map(|(_, t)| t.clone())
}
/// Payload konstruktor varian `tipe::varian` disempitkan per posisi (interpreter).
#[cold]
#[inline(never)]
pub fn sempit_payload(tipe: &str, varian: &str, args: Vec<Value>) -> Result<Vec<Value>, String> {
    let kunci = format!("{}::{}", tipe, varian);
    args.into_iter().enumerate().map(|(i, v)| match tipe_payload_f32(&kunci, i) {
        Some(t) => sempitkan(v, &t),
        None => Ok(v),
    }).collect()
}

/// Bentuk N3/N4 closure beranotasi `f32`, registri PROSES berkunci alamat badannya (badan dipegang supaya alamatnya
/// tidak dipakai ulang) — `Value::Closure` tidak membesar, closure biasa cuma membayar satu baca atom.
type BentukFn = std::sync::Arc<(Vec<Option<TypeExpr>>, Option<TypeExpr>)>;
static ADA_CLOSURE_F32: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn tabel_closure_f32() -> &'static std::sync::Mutex<std::collections::HashMap<usize, (std::sync::Arc<crate::parser::Expr>, BentukFn)>> {
    static T: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<usize, (std::sync::Arc<crate::parser::Expr>, BentukFn)>>> =
        std::sync::OnceLock::new();
    T.get_or_init(Default::default)
}
#[inline]
pub fn ada_closure_f32() -> bool { ADA_CLOSURE_F32.load(std::sync::atomic::Ordering::Relaxed) }
/// Catat bentuk closure ber-badan `body` (cuma kalau anotasinya memuat `f32`, di bawah sakelar).
pub fn daftar_closure_f32(body: &std::sync::Arc<crate::parser::Expr>, ps: &[crate::parser::FnParam], ret: Option<&TypeExpr>) {
    let Some(b) = bentuk_f32_dari(ps, ret) else { return };
    let kunci = std::sync::Arc::as_ptr(body) as usize;
    let mut t = tabel_closure_f32().lock().unwrap_or_else(|p| p.into_inner());
    t.entry(kunci).or_insert_with(|| (std::sync::Arc::clone(body), b));
    ADA_CLOSURE_F32.store(true, std::sync::atomic::Ordering::Relaxed);
}
#[cold]
#[inline(never)]
pub fn bentuk_closure_f32(body: &std::sync::Arc<crate::parser::Expr>) -> Option<BentukFn> {
    tabel_closure_f32().lock().unwrap_or_else(|p| p.into_inner())
        .get(&(std::sync::Arc::as_ptr(body) as usize)).map(|(_, b)| std::sync::Arc::clone(b))
}

/// N2: ada penugasan yang ditandai pengurai (`AssignStmt::bentuk_f32`) — satu baca atom sebelum `OnceLock`-nya.
static ADA_TUGAS_F32: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[inline]
pub fn ada_tugas_f32() -> bool { ADA_TUGAS_F32.load(std::sync::atomic::Ordering::Relaxed) }
pub fn tandai_tugas_f32() { ADA_TUGAS_F32.store(true, std::sync::atomic::Ordering::Relaxed) }
