// src/llvm/codegen_any.rs — llvm/codegen_any.rs — nilai bertag (`%JrgAny`).

use crate::lexer::Span;
use super::codegen::{Codegen, Val};
use super::types::JrgType;

/// Golongan yang bisa masuk kotak. Angkanya ikut dipancarkan ke IR, jadi ia
/// bagian dari kontrak antara pemasang dan pembuka kotak.
pub const TAG_NIL: i32 = 0;
pub const TAG_BOOL: i32 = 1;
pub const TAG_INT: i32 = 2;
pub const TAG_FLOAT: i32 = 3;
pub const TAG_RUNE: i32 = 4;
/// `f32` (rencana pecahan aturan T): payload BIT `f64` dari nilai tepatnya, jadi pembaca nilai memperlakukannya seperti
/// `TAG_FLOAT`; cuma tampil, `typeof` dan hasil `f32 op f32` yang membedakan. Dipakai hanya kalau `f32_sungguhan()`.
pub const TAG_F32: i32 = 13;
/// `f128` (P4.3, keputusan Agus 2026-12-12): pola bit 128-nya utuh di payload; bertag atau telanjang aturannya sama —
/// campuran bilangan dengan `f128` dinaikkan ke `f128` (`Codegen::pakai_f128_bertag`). Cuma ada kalau `f128_diterima()`.
pub const TAG_F128: i32 = 14;
pub const TAG_STR: i32 = 5;
pub const TAG_SLICE: i32 = 6;
pub const TAG_DICT: i32 = 7;
pub const TAG_UNIT: i32 = 8;

/// Golongan sebuah tipe, kalau ia bisa dikotak.
/// Tipe yang isinya tidak dikenal kotak (struct, tuple, enum, fungsi, channel): muatannya
/// penunjuk ke salinan nilainya, dan 24 bit atas kata-tagnya nomor tipe itu (`Codegen::tipe_buram`).
pub const TAG_BURAM: i32 = 10;

pub fn tag_untuk(t: &JrgType) -> Option<i32> {
    Some(match t {
        JrgType::Nil => TAG_NIL,
        JrgType::Unit => TAG_UNIT,
        JrgType::Bool => TAG_BOOL,
        JrgType::Rune => TAG_RUNE,
        JrgType::Str => TAG_STR,
        JrgType::Slice(_) | JrgType::Array(_, _) => TAG_SLICE,
        JrgType::Dict(_) => TAG_DICT,
        JrgType::Struct(_) | JrgType::Enum(_) | JrgType::Fn(..) | JrgType::Chan(_) | JrgType::Masa(..) | JrgType::Sinkron(_) | JrgType::Alamat => TAG_BURAM,
        JrgType::Tuple(_) | JrgType::Vektor(_) => TAG_BURAM,
        JrgType::F32 if crate::interpreter::konversi::f32_sungguhan() => TAG_F32,
        JrgType::F128 => TAG_F128,
        t if t.is_float() => TAG_FLOAT,
        t if t.is_int() => TAG_INT,
        _ => return None,
    })
}

/// Satu tipe untuk dua cabang yang bisa menghasilkan nilai (lengan `if`/`match`, `return`):
/// jenis yang sama tetap telanjang, jenis yang berbeda jadi nilai bertag, seperti di acuan.
pub fn satukan_jenis(a: &JrgType, b: &JrgType) -> JrgType {
    use JrgType as T;
    match (a, b) {
        (T::Never, x) | (x, T::Never) => x.clone(),
        _ if a == b => a.clone(),
        (T::Any, _) | (_, T::Any) => T::Any,
        // `[]` belum punya jenis elemen: ia mengikuti sisi lain.
        (T::Array(_, 0), T::Array(e, _) | T::Slice(e)) | (T::Array(e, _) | T::Slice(e), T::Array(_, 0)) =>
            T::Slice(Box::new(luruh(e))),
        (T::Array(x, _) | T::Slice(x), T::Array(y, _) | T::Slice(y)) =>
            T::Slice(Box::new(satukan_jenis(&luruh(x), &luruh(y)))),
        (T::Dict(x), T::Dict(y)) => T::Dict(Box::new(satukan_jenis(x, y))),
        (T::DictCampur(_), T::Dict(_) | T::DictCampur(_)) | (T::Dict(_), T::DictCampur(_)) =>
            T::Dict(Box::new(T::Any)),
        (T::Tuple(x), T::Tuple(y)) if x.len() == y.len() =>
            T::Tuple(x.iter().zip(y).map(|(p, q)| satukan_jenis(p, q)).collect()),
        // Lebar yang berbeda dan instans generik yang sama dasarnya diurus `coerce`.
        _ if a.is_int() && b.is_int() || a.is_float() && b.is_float() => a.clone(),
        (T::Struct(x), T::Struct(y)) | (T::Enum(x), T::Enum(y))
            if super::generik::dasar(x) == super::generik::dasar(y) => a.clone(),
        (T::Fn(..), T::Fn(..)) | (T::Unit, _) | (_, T::Unit) => a.clone(),
        _ if tag_untuk(a).is_some() && tag_untuk(b).is_some() => T::Any,
        _ => a.clone(),
    }
}

/// Apakah nilai bertipe `b` yang masuk wadah bernilai `a` mengganti JENIS isinya (dict-nya lalu
/// harus bernilai bertag)? Lebar bilangan, peluruhan array, dan `Never` bukan pergantian.
pub fn ganti_jenis_isi(a: &JrgType, b: &JrgType) -> bool {
    use JrgType as T;
    if *a == T::Any || matches!(b, T::Never | T::Unit) || a == b { return false; }
    if a.is_int() && b.is_int() || a.is_float() && b.is_float() { return false; }
    if luruh(b) == *a { return false; }
    !matches!((a, b), (T::Struct(x), T::Struct(y)) | (T::Enum(x), T::Enum(y))
        if super::generik::dasar(x) == super::generik::dasar(y))
}

/// Lukisan sebuah tipe untuk isi kotak, satu nibble per tingkat (kode sama dengan `primitif.c`).
fn lukis(t: &JrgType) -> Option<(u32, u32)> {
    let satu = |k: u32| Some((k, 4));
    match t {
        JrgType::Any => satu(1),
        JrgType::I64 => satu(2),
        JrgType::F64 => satu(3),
        JrgType::Bool => satu(4),
        JrgType::Rune => satu(5),
        JrgType::Str => satu(6),
        JrgType::Slice(e) => lukis(e).map(|(l, n)| (7 | l << 4, n + 4)),
        JrgType::Dict(v) => lukis(v).map(|(l, n)| (8 | l << 4, n + 4)),
        JrgType::DictCampur(_) => Some((8 | 1 << 4, 8)),
        _ => None,
    }
}

/// Apakah isi kotak bertipe `t` bisa dilukis (`lukis`); yang tidak, menyeberang sebagai elemen bertag.
pub fn terlukis(t: &JrgType) -> bool { lukis(t).is_some() }

/// Bentuk sebuah agregat di dalam kotak: array berukuran tetap di tingkat mana pun jadi slice.
pub fn luruh(t: &JrgType) -> JrgType {
    match t {
        JrgType::Array(e, _) | JrgType::Slice(e) => JrgType::Slice(Box::new(luruh(e))),
        JrgType::Dict(v) => JrgType::Dict(Box::new(luruh(v))),
        lain => lain.clone(),
    }
}

/// Untuk array/dict yang isinya bertipe buram: bentuk ber-isi nilai bertag-nya.
pub fn isi_buram(t: &JrgType) -> Option<JrgType> {
    // Juga yang buramnya lebih dalam (`[[Some(1)]]`): dulu terlukis tanpa nomor tipe, jadi `json::` dan
    // kawan-kawan harus lewat jembatan, yang tidak ada di kernel `--bebas`.
    // Isi yang deskriptornya tidak muat 24 bit (lebih dari 6 lapis, AGI-20261120-20) juga dikotak per elemen.
    let dalam = |e: &JrgType| matches!(tag_untuk(e), Some(TAG_BURAM | TAG_F128)) || isi_buram(e).is_some()
        || lukis(&luruh(e)).is_some_and(|(_, n)| n > 24);
    match t {
        JrgType::Slice(e) | JrgType::Array(e, _) if dalam(e) => Some(JrgType::Slice(Box::new(JrgType::Any))),
        JrgType::Dict(e) if dalam(e) => Some(JrgType::Dict(Box::new(JrgType::Any))),
        _ => None,
    }
}

/// Nama sebuah tipe agregat seperti yang ditulis pesan `jrg_any_ubah`.
pub fn nama_isi(t: &JrgType) -> String {
    match t {
        JrgType::Slice(e) | JrgType::Array(e, _) => format!("array<{}>", nama_isi(e)),
        JrgType::Dict(v) => format!("dict<{}>", nama_isi(v)),
        JrgType::DictCampur(_) => "dict<campur>".to_string(),
        JrgType::Any => "campur".to_string(),
        lain => lain.nama_typeof(),
    }
}

/// Satu cabang yang bisa menghasilkan nilai, untuk `Codegen::jenis_cabang`.
pub(crate) enum Cabang<'a> {
    Ekspr(&'a crate::parser::Expr),
    Blok(&'a crate::parser::Block),
}

impl Codegen {
    /// Tipe bersama cabang-cabang `if`/ternary yang jenisnya BERBEDA (`None` kalau sama atau
    /// tak terbaca): dibaca sekilas dulu, lalu dengan menurunkan tiap cabang di satu salinan.
    pub(crate) fn jenis_cabang(&mut self, cabang: &[Cabang]) -> Option<JrgType> {
        let sekilas = |cg: &Codegen, e: &crate::parser::Expr| cg.peek_expr_type(e)
            .or_else(|| super::codegen_expr::tipe_bawaan_ekspresi(e));
        let ts: Vec<Option<JrgType>> = cabang.iter().map(|c| match c {
            Cabang::Ekspr(e) => sekilas(self, e),
            Cabang::Blok(b) if b.stmts.is_empty() => b.tail.as_ref().and_then(|e| sekilas(self, e)),
            Cabang::Blok(_) => None,
        }).collect();
        let ts: Vec<JrgType> = if ts.iter().all(|t| t.is_some()) {
            ts.into_iter().flatten().collect()
        } else {
            if self.kedalaman_cabang >= 3 { return None; }
            // Badan fungsi yang sudah jadi tidak dibaca salinannya; tanpa ini tiap `if` menyalin modulnya.
            let jadi = std::mem::take(&mut self.fn_defs);
            let mut salinan = self.clone();
            self.fn_defs = jadi;
            salinan.mode_duga = true;
            salinan.kedalaman_cabang += 1;
            salinan.separuh_duga = (None, None);
            let mut ts = Vec::with_capacity(cabang.len());
            for c in cabang {
                let l = salinan.fresh_label("duga.cabang.");
                if salinan.is_terminated() { salinan.start_block(l); } else {
                    salinan.terminate(format!("br label %{}", l));
                    salinan.start_block(l);
                }
                let v = match c {
                    Cabang::Ekspr(e) => salinan.codegen_expr(e, None),
                    Cabang::Blok(b) => salinan.codegen_block_expr(b, None),
                }.ok()?;
                ts.push(if salinan.is_terminated() { JrgType::Never } else { v.ty });
            }
            // `c $ Ok(a) : Err(b)`: dua separuh itu bersama-sama menyebut `Result<A, B>`, seperti
            // penduga tipe kembalian fungsi; separuh yang tidak terlihat bertag.
            if ts.iter().all(|t| *t == JrgType::Never) {
                let (t, e) = salinan.separuh_duga.clone();
                if t.is_some() || e.is_some() {
                    let (t, e) = (t.unwrap_or(JrgType::Any), e.unwrap_or(JrgType::Any));
                    return Some(JrgType::Enum(self.instantiate_result(&t, &e)));
                }
            }
            ts
        };
        if ts.iter().any(|t| *t == JrgType::Unit) { return None; }
        let bersama = ts.iter().fold(JrgType::Never, |a, t| satukan_jenis(&a, t));
        let pertama = ts.iter().find(|t| **t != JrgType::Never)?;
        // Cabang yang separuh tipenya belum terlihat (`None`) mengikuti cabang lain.
        (bersama != *pertama || ts.iter().any(|t| *t == JrgType::Never)).then_some(bersama)
    }
}

impl Codegen {
    /// Truthiness acuan atas nilai bertag, dipilih dari golongannya saat jalan: `nil`/`()` falsy, bool isinya,
    /// angka bukan nol (NaN falsy), teks/array/dict tidak kosong; rune, struct, enum, tuple, fungsi selalu truthy.
    pub(crate) fn kebenaran_any(&mut self, v: &Val) -> Val {
        let slot = self.alloca_typed("anyb.", &JrgType::Any);
        self.emit(format!("store %JrgAny {}, ptr {}", v.text, slot));
        let w = self.fresh("anyw.");
        self.emit(format!("{} = load i32, ptr {}", w, slot));
        let g = self.fresh("anyg.");
        self.emit(format!("{} = and i32 {}, 255", g, w));
        let mp = self.fresh("anym.");
        self.emit(format!("{} = getelementptr %JrgAny, ptr {}, i32 0, i32 1", mp, slot));
        let hasil = self.alloca_raw("anybh.", "i1", Some(1));
        let l = |cg: &mut Codegen, s: &str| cg.fresh_label(s);
        let (ya, tidak, bool_, bulat, pecah, panjang, usai) = (l(self, "anyb.ya."), l(self, "anyb.tidak."),
            l(self, "anyb.bool."), l(self, "anyb.int."), l(self, "anyb.float."), l(self, "anyb.len."), l(self, "anyb.usai."));
        let f128 = self.fresh_label("anyb.f128.");
        self.terminate(format!(
            "switch i32 {}, label %{} [ i32 {}, label %{} i32 {}, label %{} i32 {}, label %{} i32 {}, label %{} \
             i32 {}, label %{} i32 {}, label %{} i32 {}, label %{} i32 {}, label %{}{} ]",
            g, ya, TAG_NIL, tidak, TAG_UNIT, tidak, TAG_BOOL, bool_, TAG_INT, bulat, TAG_FLOAT, pecah,
            TAG_STR, panjang, TAG_SLICE, panjang, TAG_DICT, panjang, kasus_f32(&pecah) + &kasus_f128(&f128)));
        let simpan = |cg: &mut Codegen, isi: &str, usai: &str| {
            cg.emit(format!("store i1 {}, ptr {}", isi, hasil));
            cg.terminate(format!("br label %{}", usai));
        };
        self.start_block(ya);
        simpan(self, "true", &usai);
        self.start_block(tidak);
        simpan(self, "false", &usai);
        for (blok, muat, banding) in [(bool_, "i8", "icmp ne i8 {}, 0"), (bulat, "i64", "icmp ne i64 {}, 0"),
                                      (pecah, "double", "fcmp one double {}, 0.0")] {
            self.start_block(blok);
            let x = self.fresh("anybx.");
            self.emit(format!("{} = load {}, ptr {}", x, muat, mp));
            let c = self.fresh("anybc.");
            self.emit(format!("{} = {}", c, banding.replace("{}", &x)));
            simpan(self, &c, &usai);
        }
        if crate::interpreter::konversi::f128_diterima() {
            self.start_block(f128);
            let x = self.fresh("anybx.");
            self.emit(format!("{} = load fp128, ptr {}, align 8", x, mp));
            let b = self.benar_f128(&Val { text: x, ty: JrgType::F128 });
            let c = self.fresh("anybc.");
            self.emit(format!("{} = icmp ne i8 {}, 0", c, b.text));
            simpan(self, &c, &usai);
        }
        self.start_block(panjang);
        let np = self.fresh("anybn.");
        self.emit(format!("{} = getelementptr i64, ptr {}, i64 1", np, mp));
        let n = self.fresh("anybx.");
        self.emit(format!("{} = load i64, ptr {}", n, np));
        let c = self.fresh("anybc.");
        self.emit(format!("{} = icmp ne i64 {}, 0", c, n));
        simpan(self, &c, &usai);
        self.start_block(usai);
        let r = self.fresh("anybr.");
        self.emit(format!("{} = load i1, ptr {}", r, hasil));
        self.from_i1(&r)
    }
}

impl Codegen {
    /// Kata-tag sebuah array/dict: tag di 8 bit bawah, lukisan ISINYA di 24 bit atas. Isi
    /// yang tak terlukis (struct, tuple, lebar lain) memakai nomor daftar: cuma sama-persis yang cocok.
    pub(crate) fn kata_kotak(&mut self, t: &JrgType) -> Option<i32> {
        let (tag, isi) = match t {
            JrgType::Slice(e) | JrgType::Array(e, _) => (TAG_SLICE, (**e).clone()),
            JrgType::Dict(v) => (TAG_DICT, (**v).clone()),
            JrgType::DictCampur(_) => (TAG_DICT, JrgType::Any),
            _ => return None,
        };
        let bit = match lukis(&isi) {
            Some((l, n)) if n <= 24 => l,
            _ => {
                let frag = isi.mangle_frag();
                let no = match self.jenis_buram.iter().position(|x| *x == frag) {
                    Some(i) => i,
                    None => { self.jenis_buram.push(frag); self.jenis_buram.len() - 1 }
                };
                15 | ((no as u32 + 1) & 0xF_FFFF) << 4
            }
        };
        Some((tag as u32 | bit << 8) as i32)
    }

    /// Masukkan sebuah nilai ke dalam kotak bertag.
    pub fn kotak_any(&mut self, v: &Val, span: Span) -> Result<Val, String> {
        if v.ty == JrgType::Any { return Ok(v.clone()); }
        // Dict campur sama penyangganya dengan `dict<campur>`; yang hilang cuma tabel per-kuncinya.
        let samakan = samakan_dict(v);
        let v = &samakan;
        // Array berukuran tetap yang BERSARANG diluruhkan dulu, supaya isinya terlukis.
        let luruhan = luruh(&v.ty);
        let bersarang = matches!(&v.ty, JrgType::Array(e, _) | JrgType::Slice(e) | JrgType::Dict(e) if luruh(e) != **e);
        let diluruhkan;
        let v = if bersarang {
            diluruhkan = self.coerce(v, &luruhan);
            if diluruhkan.ty == luruhan { &diluruhkan } else { v }
        } else { v };
        // Array/dict ber-isi tipe buram masuk kotak sebagai ber-isi nilai bertag: tiap isinya
        // dikotakkan sendiri, jadi kotaknya tetap bisa dicetak dan dibuka per elemen.
        let dibungkus;
        let v = match isi_buram(&v.ty) {
            Some(tujuan) => {
                dibungkus = self.coerce(v, &tujuan);
                if dibungkus.ty == tujuan { &dibungkus } else { v }
            }
            None => v,
        };
        let tag = tag_untuk(&v.ty).ok_or_else(|| super::galat::tandai(span, format!(
            "nilai bertipe `{}` tidak bisa disimpan di tempat yang isinya campur tipe\n\
             bantuan: pisahkan jadi nilai-nilai bertipe sama, atau pakai struct\n\
             catatan: yang bisa dikotak: nil, bool, int, float, rune, string, \
             array, dan dict",
            v.ty.display_name())))?;

        // Slot dipakai supaya muatannya bisa ditulis lewat penunjuk yang
        // di-cast — `insertvalue` ke `[2 x i64]` akan menuntut penyalinan
        // bita per bita untuk setiap bentuk muatan.
        let slot = self.alloca_typed("anybox.", &JrgType::Any);
        let tp = self.fresh("anyt.");
        self.emit(format!("{} = getelementptr %JrgAny, ptr {}, i32 0, i32 0", tp, slot));
        let kata = if tag == TAG_BURAM { self.kata_buram(&v.ty) } else { self.kata_kotak(&v.ty).unwrap_or(tag) };
        self.emit(format!("store i32 {}, ptr {}", kata, tp));

        let mp = self.fresh("anym.");
        self.emit(format!("{} = getelementptr %JrgAny, ptr {}, i32 0, i32 1", mp, slot));
        // Muatannya dinolkan lebih dulu.
        self.emit(format!("store [2 x i64] zeroinitializer, ptr {}", mp));

        if tag == TAG_BURAM {
            // Nilainya disalin ke heap; kotaknya memegang penunjuknya.
            let uk = self.types.sizeof(&v.ty).max(1);
            let al = self.types.alignof(&v.ty).max(1);
            self.ensure_extern("declare ptr @jrg_alloc(i64, i64)", "jrg_alloc");
            let buf = self.fresh("anybur.");
            self.emit(format!("{} = call ptr @jrg_alloc(i64 {}, i64 {})", buf, uk, al));
            self.emit(format!("store {} {}, ptr {}", v.ty.llvm_ty(), v.text, buf));
            self.emit(format!("store ptr {}, ptr {}", buf, mp));
            return Ok(self.load_place(&slot, &JrgType::Any));
        }
        // Bulat di luar 64 bit bertanda (`u64`/`i128`/`u128`): kotak buram ber-tipe `i128` — penunjuk ke salinannya, jadi
        // tampil, `typeof`, `==` dan buka ke `i128` lewat jalur buram; yang muat tetap `TAG_INT` biasa.
        if tag == TAG_INT && matches!(v.ty, JrgType::U64 | JrgType::I128 | JrgType::U128) {
            return self.kotak_bulat_lebar(v, span);
        }
        if tag == TAG_F128 {
            self.emit(format!("store fp128 {}, ptr {}, align 8", v.text, mp));
            return Ok(self.load_place(&slot, &JrgType::Any));
        }
        let nilai = match tag {
            TAG_INT => self.coerce_longgar(v, &JrgType::int_bawaan()),
            TAG_FLOAT | TAG_F32 => self.coerce_longgar(v, &JrgType::F64),
            TAG_NIL | TAG_UNIT => Val { text: "0".into(), ty: JrgType::lebar_mesin() },
            _ => v.clone(),
        };
        if !matches!(tag, TAG_NIL | TAG_UNIT) {
            let ty_simpan = match tag {
                TAG_SLICE => JrgType::Slice(Box::new(JrgType::lebar_mesin())),
                _ => nilai.ty.clone(),
            };
            // Array tetap diluruhkan jadi slice lebih dulu: `[2 x i64]` panjangnya
            // bagian dari TIPENYA, dan kotak tidak menyimpan panjang di tagnya.
            let nilai = match &v.ty {
                JrgType::Array(elem, n) => {
                    let uk = self.types.sizeof(elem).max(1) * *n as u64;
                    let al = self.types.alignof(elem).max(1);
                    self.ensure_extern("declare ptr @jrg_alloc(i64, i64)", "jrg_alloc");
                    let buf = self.fresh("anyarr.");
                    self.emit(format!("{} = call ptr @jrg_alloc(i64 {}, i64 {})", buf, uk, al));
                    let src = self.alloca_typed("anysrc.", &v.ty);
                    self.emit(format!("store {} {}, ptr {}", v.ty.llvm_ty(), v.text, src));
                    self.ensure_extern(
                        "declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)",
                        "llvm.memcpy.p0.p0.i64");
                    self.emit(format!(
                        "call void @llvm.memcpy.p0.p0.i64(ptr {}, ptr {}, i64 {}, i1 false)",
                        buf, src, uk));
                    self.rakit_slice(&buf, &n.to_string(), elem)
                }
                _ => nilai,
            };
            self.emit(format!("store {} {}, ptr {}", ty_simpan.llvm_ty(), nilai.text, mp));
        }
        Ok(self.load_place(&slot, &JrgType::Any))
    }

    /// Keluarkan nilai dari kotak, ke tipe yang sudah diketahui.
    pub fn buka_any(&mut self, v: &Val, tujuan: &JrgType, span: Span) -> Result<Val, String> {
        if *tujuan == JrgType::Any { return Ok(v.clone()); }
        tag_untuk(tujuan).ok_or_else(|| super::galat::tandai(span, format!(
            "tidak bisa membaca nilai bertipe `{}` dari tempat yang isinya campur tipe",
            tujuan.display_name())))?;
        // Array berukuran tetap: dibuka sebagai slice, lalu panjangnya harus persis.
        if let JrgType::Array(e, n) = tujuan {
            let s = self.buka_any(v, &JrgType::Slice(e.clone()), span)?;
            let (p, l) = self.bagian_koleksi_pub(&s, e);
            let beda = self.fresh("anyal.");
            self.emit(format!("{} = icmp ne i64 {}, {}", beda, l, n));
            let (gagal, lanjut) = (self.fresh_label("anyal.gagal."), self.fresh_label("anyal.ok."));
            self.terminate(format!("br i1 {}, label %{}, label %{}, !prof !0", beda, gagal, lanjut));
            self.start_block(gagal);
            self.panik(&format!(
                "array di tempat campur tipe tidak berisi tepat {} elemen, jadi tidak bisa mengisi tempat bertipe `{}`",
                n, tujuan.display_name()));
            self.start_block(lanjut);
            return Ok(self.load_place(&p, tujuan));
        }
        // Array ber-isi tipe buram: dibuka sebagai array bertag, lalu tiap elemennya dibuka.
        if let (Some(antara), JrgType::Slice(e) | JrgType::Dict(e)) = (isi_buram(tujuan), tujuan) {
            let s = self.buka_any(v, &antara, span)?;
            let hasil = self.coerce(&s, tujuan);
            if hasil.ty == *tujuan { return Ok(hasil); }
            // Buramnya lebih dalam (`[][]Option<int>`): tiap isi dibuka sendiri, sampai ke dalam.
            let e = (**e).clone();
            let r = if matches!(tujuan, JrgType::Slice(_)) { self.ubah_tiap_elemen(&s, &JrgType::Any, &e) }
                else { self.ubah_tiap_nilai(&s, &JrgType::Any, &e) };
            if let Some(r) = r { return Ok(r); }
        }
        if let Some(kata) = self.kata_kotak(tujuan) {
            return Ok(self.buka_agregat(v, tujuan, kata, None));
        }
        if tag_untuk(tujuan) == Some(TAG_BURAM) { return Ok(self.buka_buram(v, tujuan)); }
        if matches!(tujuan, JrgType::U64 | JrgType::I128 | JrgType::U128) { return Ok(self.buka_bulat_lebar(v, tujuan)); }
        let slot = self.alloca_typed("anyunbox.", &JrgType::Any);
        self.emit(format!("store %JrgAny {}, ptr {}", v.text, slot));
        let mp = self.fresh("anym.");
        self.emit(format!("{} = getelementptr %JrgAny, ptr {}, i32 0, i32 1", mp, slot));
        match tujuan {
            JrgType::Nil => Ok(Val { text: "zeroinitializer".into(), ty: JrgType::Nil }),
            JrgType::Unit => Ok(Val::unit()),
            // Payload cuma sejajar 8; `fp128` tanpa `align` dianggap 16 (`movaps` gagal).
            JrgType::F128 => {
                let r = self.fresh("anyv.");
                self.emit(format!("{} = load fp128, ptr {}, align 8", r, mp));
                Ok(Val { text: r, ty: JrgType::F128 })
            }
            _ => {
                let lebar = match tag_untuk(tujuan) {
                    Some(TAG_INT) => JrgType::int_bawaan(),
                    Some(TAG_FLOAT) | Some(TAG_F32) => JrgType::F64,
                    _ => tujuan.clone(),
                };
                let r = self.fresh("anyv.");
                self.emit(format!("{} = load {}, ptr {}", r, lebar.llvm_ty(), mp));
                let v = Val { text: r, ty: lebar };
                // Payload pecahan selalu `double`; ke `f32` dibulatkan (tepat kalau asalnya `f32`).
                if *tujuan == JrgType::F32 { return Ok(self.coerce_longgar(&v, tujuan)); }
                Ok(self.coerce(&v, tujuan))
            }
        }
    }

    /// `i1`: kotak berisi buram `i128`.
    pub(crate) fn kotak_lebar(&mut self, v: &Val) -> String {
        let kata = self.kata_buram(&JrgType::I128);
        self.pakai_buram = true;
        let slot = self.alloca_typed("anykl.", &JrgType::Any);
        self.emit(format!("store %JrgAny {}, ptr {}", v.text, slot));
        let (w, r) = (self.fresh("anykl."), self.fresh("anykl."));
        self.emit(format!("{} = load i32, ptr {}", w, slot));
        self.emit(format!("{} = icmp eq i32 {}, {}", r, w, kata));
        r
    }

    /// `i1`: kotak berisi bilangan — bulat, pecahan, atau buram `i128`.
    pub(crate) fn kotak_bilangan(&mut self, v: &Val, tag: &Val) -> String {
        let lebar = self.kotak_lebar(v);
        let (a, b, c, d) = (self.fresh("anykn."), self.fresh("anykn."), self.fresh("anykn."), self.fresh("anykn."));
        self.emit(format!("{} = icmp eq i32 {}, {}", a, tag.text, TAG_INT));
        self.emit(format!("{} = icmp eq i32 {}, {}", b, tag.text, TAG_FLOAT));
        let b = self.tag_pecahan(tag, b);
        self.emit(format!("{} = or i1 {}, {}", c, a, b));
        self.emit(format!("{} = or i1 {}, {}", d, c, lebar));
        d
    }

    /// `i1`: kedua kotak bulat (`TAG_INT` atau buram `i128`) dan paling sedikit satu buram `i128`.
    pub(crate) fn dua_bulat_lebar(&mut self, l: &Val, r: &Val, lt: &Val, rt: &Val) -> String {
        let kata = self.kata_buram(&JrgType::I128);
        self.pakai_buram = true;
        let mut bagian = Vec::new();
        for (v, t) in [(l, lt), (r, rt)] {
            let slot = self.alloca_typed("anykw.", &JrgType::Any);
            self.emit(format!("store %JrgAny {}, ptr {}", v.text, slot));
            let (w, lb, bi, ok) = (self.fresh("anykw."), self.fresh("anykw."), self.fresh("anykw."), self.fresh("anykw."));
            self.emit(format!("{} = load i32, ptr {}", w, slot));
            self.emit(format!("{} = icmp eq i32 {}, {}", lb, w, kata));
            self.emit(format!("{} = icmp eq i32 {}, {}", bi, t.text, TAG_INT));
            self.emit(format!("{} = or i1 {}, {}", ok, lb, bi));
            bagian.push((lb, ok));
        }
        let (a, b, c) = (self.fresh("anykw."), self.fresh("anykw."), self.fresh("anykw."));
        self.emit(format!("{} = and i1 {}, {}", a, bagian[0].1, bagian[1].1));
        self.emit(format!("{} = or i1 {}, {}", b, bagian[0].0, bagian[1].0));
        self.emit(format!("{} = and i1 {}, {}", c, a, b));
        c
    }

    /// Kotak ke bulat lebar: `TAG_INT` (64 bit) atau buram `i128`; selain itu gagal menyebut tipe aslinya.
    fn buka_bulat_lebar(&mut self, v: &Val, tujuan: &JrgType) -> Val {
        let slot = self.alloca_typed("anylb.", &JrgType::Any);
        self.emit(format!("store %JrgAny {}, ptr {}", v.text, slot));
        let w = self.fresh("anylbw.");
        self.emit(format!("{} = load i32, ptr {}", w, slot));
        let mp = self.fresh("anym.");
        self.emit(format!("{} = getelementptr %JrgAny, ptr {}, i32 0, i32 1", mp, slot));
        let kata = self.kata_buram(&JrgType::I128);
        self.pakai_buram = true;
        let (lebar, bawah, a, b) = (self.fresh("anylb."), self.fresh("anylb."), self.fresh("anylb."), self.fresh("anylb."));
        self.emit(format!("{} = icmp eq i32 {}, {}", lebar, w, kata));
        self.emit(format!("{} = and i32 {}, 255", bawah, w));
        self.emit(format!("{} = icmp eq i32 {}, {}", a, bawah, TAG_INT));
        self.emit(format!("{} = or i1 {}, {}", b, a, lebar));
        let c = self.fresh("anylb.");
        self.emit(format!("{} = xor i1 {}, true", c, b));
        let kotak = v.clone();
        let nama = tujuan.nama_typeof();
        self.gagal_bila(&c, |cg| cg.panik_tipe_any(&kotak, |t| format!(
            "nilai bertipe `{}` tidak bisa mengisi tempat yang bertipe `{}` — di backend `--emit-llvm` \
             tipe sebuah tempat tetap (interpreter dan `--vm` menyimpan tipe bersama nilainya)", t, nama)));
        let (p, x, y, r) = (self.fresh("anylb."), self.fresh("anylb."), self.fresh("anylb."), self.fresh("anylb."));
        // Dua bacaan tanpa cabang: penunjuk cuma dibaca kalau katanya buram (`select` atas alamatnya).
        self.emit(format!("{} = load ptr, ptr {}", p, mp));
        self.emit(format!("{} = select i1 {}, ptr {}, ptr {}", x, lebar, p, mp));
        self.emit(format!("{} = load i128, ptr {}, align 8", y, x));
        let k = self.fresh("anylb.");
        self.emit(format!("{} = load i64, ptr {}", k, mp));
        let ks = self.fresh("anylb.");
        self.emit(format!("{} = sext i64 {} to i128", ks, k));
        self.emit(format!("{} = select i1 {}, i128 {}, i128 {}", r, lebar, y, ks));
        let v128 = Val { text: r, ty: JrgType::I128 };
        self.coerce(&v128, tujuan)
    }

    /// Bulat lebar ke kotak: `TAG_INT` kalau muat 64 bit bertanda, selain itu buram `i128`.
    fn kotak_bulat_lebar(&mut self, v: &Val, span: Span) -> Result<Val, String> {
        let t = v.ty.llvm_ty();
        let (a, b, c) = (self.fresh("anyb."), self.fresh("anyb."), self.fresh("anyb."));
        let besar = if v.ty == JrgType::I128 { "sgt" } else { "ugt" };
        self.emit(format!("{} = icmp {} {} {}, 9223372036854775807", a, besar, t, v.text));
        if v.ty == JrgType::I128 {
            self.emit(format!("{} = icmp slt i128 {}, -9223372036854775808", b, v.text));
        } else {
            self.emit(format!("{} = or i1 false, false", b));
        }
        self.emit(format!("{} = or i1 {}, {}", c, a, b));
        if v.ty == JrgType::U128 {
            // Di atas `i128::MAX` tidak punya padanan di nilai JRG mana pun.
            let d = self.fresh("anyb.");
            self.emit(format!("{} = icmp ugt i128 {}, 170141183460469231731687303715884105727", d, v.text));
            let pesan = format!("bilangan {} tidak muat di nilai bertag backend `--emit-llvm` (128 bit bertanda) — \
                simpan di tempat bertipe `u128` sendiri, bukan di wadah campur", super::codegen_konversi::PENANDA);
            let vv = v.clone();
            self.gagal_bila(&d, |cg| cg.panik_sisip(&pesan, &super::codegen_konversi::Cetak::Bulat(vv)));
        }
        let hasil = self.alloca_typed("anylbr.", &JrgType::Any);
        let (l_bur, l_int, l_gab) = (self.fresh_label("anylbr.b."), self.fresh_label("anylbr.i."), self.fresh_label("anylbr.g."));
        self.terminate(format!("br i1 {}, label %{}, label %{}, !prof !0", c, l_bur, l_int));
        self.start_block(l_bur);
        let w = self.coerce_longgar(v, &JrgType::I128);
        self.ensure_extern("declare ptr @jrg_alloc(i64, i64)", "jrg_alloc");
        let buf = self.fresh("anybur.");
        self.emit(format!("{} = call ptr @jrg_alloc(i64 16, i64 16)", buf));
        self.emit(format!("store i128 {}, ptr {}", w.text, buf));
        let kata = self.kata_buram(&JrgType::I128);
        let tp = self.fresh("anyt.");
        self.emit(format!("{} = getelementptr %JrgAny, ptr {}, i32 0, i32 0", tp, hasil));
        self.emit(format!("store i32 {}, ptr {}", kata, tp));
        let mp = self.fresh("anym.");
        self.emit(format!("{} = getelementptr %JrgAny, ptr {}, i32 0, i32 1", mp, hasil));
        self.emit(format!("store [2 x i64] zeroinitializer, ptr {}", mp));
        self.emit(format!("store ptr {}, ptr {}", buf, mp));
        self.pakai_buram = true;
        self.terminate(format!("br label %{}", l_gab));
        self.start_block(l_int);
        let kecil = self.coerce_longgar(v, &JrgType::int_bawaan());
        let k = self.kotak_any(&kecil, span)?;
        self.emit(format!("store %JrgAny {}, ptr {}", k.text, hasil));
        self.terminate(format!("br label %{}", l_gab));
        self.start_block(l_gab);
        Ok(self.load_place(&hasil, &JrgType::Any))
    }

    /// Kata-tag sebuah tipe buram: `TAG_BURAM` + nomor urutnya di `tipe_buram`.
    pub(crate) fn kata_buram(&mut self, t: &JrgType) -> i32 {
        let no = match self.tipe_buram.iter().position(|x| x == t) {
            Some(i) => i,
            None => { self.tipe_buram.push(t.clone()); self.tipe_buram.len() - 1 }
        };
        TAG_BURAM | ((no as i32 + 1) << 8)
    }

    /// Nilai bertipe buram keluar dari kotak: kata-tagnya harus PERSIS milik `tujuan`.
    fn buka_buram(&mut self, v: &Val, tujuan: &JrgType) -> Val {
        let kata = self.kata_buram(tujuan);
        let slot = self.alloca_typed("anybk.", &JrgType::Any);
        self.emit(format!("store %JrgAny {}, ptr {}", v.text, slot));
        let w = self.fresh("anyw.");
        self.emit(format!("{} = load i32, ptr {}", w, slot));
        let beda = self.fresh("anybb.");
        self.emit(format!("{} = icmp ne i32 {}, {}", beda, w, kata));
        let (gagal, lanjut) = (self.fresh_label("anybk.gagal."), self.fresh_label("anybk.ok."));
        self.terminate(format!("br i1 {}, label %{}, label %{}, !prof !0", beda, gagal, lanjut));
        self.start_block(gagal);
        let kotak = v.clone();
        let nama = tujuan.nama_typeof();
        self.panik_tipe_any(&kotak, |t| format!(
            "nilai bertipe `{}` tidak bisa mengisi tempat yang bertipe `{}` — di backend `--emit-llvm` \
             tipe sebuah tempat tetap (interpreter dan `--vm` menyimpan tipe bersama nilainya)", t, nama));
        self.start_block(lanjut);
        let mp = self.fresh("anym.");
        self.emit(format!("{} = getelementptr %JrgAny, ptr {}, i32 0, i32 1", mp, slot));
        let p = self.fresh("anybp.");
        self.emit(format!("{} = load ptr, ptr {}", p, mp));
        self.load_place(&p, tujuan)
    }

    /// Badan `@tampil.buram.N(ptr)`: tampilan nilai bertipe buram ke-N, lewat pencetak tipenya.
    pub(crate) fn pancarkan_tampil_buram(&mut self, no: usize) -> Result<(), String> {
        let t = self.tipe_buram[no].clone();
        self.mulai_fungsi_kosong(JrgType::Str);
        let v = self.load_place("%p", &t);
        let teks = self.build_display_str(&v)?;
        self.emit_return(&teks, &JrgType::Str);
        let badan = self.take_function_body();
        self.tambah_definisi(format!(
            "define internal %JrgStr @tampil.buram.{}(ptr %p) nounwind {{\n{}}}\n", no + 1, badan));
        self.selesai_fungsi_kosong();
        Ok(())
    }

    /// Badan `@sama.buram.N(ptr, ptr) -> i8`: `==` dua nilai bertipe buram ke-N. Tipe yang tidak
    /// punya kesamaan (fungsi, channel) gagal saat jalan, seperti di dua mesin lain.
    pub(crate) fn pancarkan_sama_buram(&mut self, no: usize) {
        let t = self.tipe_buram[no].clone();
        let nol = crate::lexer::Span { lo: crate::lexer::BytePos(0), hi: crate::lexer::BytePos(0), file_id: 0 };
        // Dipanggil lewat `@jrg_sama_buram`, yang sudah memasang situs pemanggilnya.
        let lama = std::mem::replace(&mut self.warisi_situs, true);
        self.mulai_fungsi_kosong(JrgType::Bool);
        let (a, b) = (self.load_place("%a", &t), self.load_place("%b", &t));
        let slot = self.alloca_raw("sbur.", "i8", Some(1));
        self.emit(format!("store i8 1, ptr {}", slot));
        if self.kumpul_sama(&slot, &t, &a.text, &b.text, nol).is_err() {
            let _ = self.take_function_body();
            self.selesai_fungsi_kosong();
            self.mulai_fungsi_kosong(JrgType::Bool);
            let nama = t.nama_typeof();
            self.panik(&crate::interpreter::pesan_banding(&nama, &nama));
        } else {
            let r = self.fresh("sburr.");
            self.emit(format!("{} = load i8, ptr {}", r, slot));
            self.terminate(format!("ret i8 {}", r));
        }
        let badan = self.take_function_body();
        self.tambah_definisi(format!(
            "define internal i8 @sama.buram.{}(ptr %a, ptr %b) nounwind {{\n{}}}\n", no + 1, badan));
        self.selesai_fungsi_kosong();
        self.warisi_situs = lama;
    }

    /// `@jrg_sama_buram(kata, ptr, ptr)`: pemilih pembanding per nomor tipe buram.
    pub(crate) fn definisi_sama_buram(&self) -> String {
        let mut kepala = String::from("define internal i8 @jrg_sama_buram(i32 %w, ptr %a, ptr %b) {\nentry:\n  switch i32 %w, label %lain [");
        let mut badan = String::new();
        for i in 0..self.sama_terpancar {
            kepala.push_str(&format!(" i32 {}, label %b{}", TAG_BURAM | ((i as i32 + 1) << 8), i + 1));
            badan.push_str(&format!("b{0}:\n  %r{0} = call i8 @sama.buram.{0}(ptr %a, ptr %b)\n  ret i8 %r{0}\n", i + 1));
        }
        format!("{} ]\n{}lain:\n  ret i8 0\n}}\n", kepala, badan)
    }

    /// `@jrg_buram_aritas(kata)`: jumlah elemen kalau tipenya tuple (juga 0), -1 kalau bukan.
    pub(crate) fn definisi_aritas_buram(&self) -> String {
        let mut aritas = String::from("define internal i32 @jrg_buram_aritas(i32 %w) {\nentry:\n  switch i32 %w, label %lain [");
        let mut ba = String::new();
        for (i, t) in self.tipe_buram.iter().enumerate() {
            if let JrgType::Tuple(ts) = t {
                aritas.push_str(&format!(" i32 {}, label %b{}", TAG_BURAM | ((i as i32 + 1) << 8), i + 1));
                ba.push_str(&format!("b{}:\n  ret i32 {}\n", i + 1, ts.len()));
            }
        }
        format!("{} ]\n{}lain:\n  ret i32 -1\n}}\n", aritas, ba)
    }

    /// `@jrg_tampil_buram(kata, ptr)` dan `@jrg_typeof_buram(kata)`: pemilih per nomor tipe.
    pub(crate) fn definisi_buram(&self) -> String {
        let mut konst = String::new();
        let mut tampil = String::from("define internal %JrgStr @jrg_tampil_buram(i32 %w, ptr %p) cold {\nentry:\n  switch i32 %w, label %lain [");
        let mut nama = String::from("define internal %JrgStr @jrg_typeof_buram(i32 %w, ptr %p) cold {\nentry:\n  switch i32 %w, label %lain [");
        let (mut bt, mut bn) = (String::new(), String::new());
        let teks = |i: usize, t: &str| format!(
            "@.tbur.{} = private unnamed_addr constant [{} x i8] c\"{}\", align 1\n", i, t.len(), super::mangle::llvm_escape(t.as_bytes()));
        for (i, t) in self.tipe_buram.iter().enumerate() {
            let kata = TAG_BURAM | ((i as i32 + 1) << 8);
            let ty = t.nama_typeof();
            konst.push_str(&teks(i + 1, &ty));
            tampil.push_str(&format!(" i32 {}, label %b{}", kata, i + 1));
            nama.push_str(&format!(" i32 {}, label %b{}", kata, i + 1));
            if i < self.buram_terpancar {
                bt.push_str(&format!("b{0}:\n  %r{0} = call %JrgStr @tampil.buram.{0}(ptr %p)\n  ret %JrgStr %r{0}\n", i + 1));
            } else {
                bt.push_str(&format!("b{}:\n  br label %lain\n", i + 1));
            }
            // Fungsi bernama dan closure satu tipe statis: lingkungannya (null = bernama) yang membedakan.
            // Tanpa lingkungan: `@jrg_jenis_fn` seperti nilai fungsi langsung (`native_fn`, `enum_ctor:E::A`, `function`).
            if matches!(t, JrgType::Fn(..)) {
                bn.push_str(&format!(
                    "b{0}:\n  %e{0} = getelementptr %JrgFn, ptr %p, i32 0, i32 1\n  %v{0} = load ptr, ptr %e{0}\n  \
                     %n{0} = icmp eq ptr %v{0}, null\n  br i1 %n{0}, label %bf{0}, label %bc{0}\n\
                     bf{0}:\n  %k{0} = load ptr, ptr %p\n  %j{0} = call %JrgStr @jrg_jenis_fn(ptr %k{0})\n  ret %JrgStr %j{0}\n\
                     bc{0}:\n  ret %JrgStr {{ ptr @.tbur.c, i64 7 }}\n", i + 1));
                continue;
            }
            bn.push_str(&format!("b{}:\n  ret %JrgStr {{ ptr @.tbur.{}, i64 {} }}\n", i + 1, i + 1, ty.len()));
        }
        konst.push_str(&teks(0, "<nilai>"));
        konst.push_str("@.tbur.c = private unnamed_addr constant [7 x i8] c\"closure\", align 1\n");
        let lain = "lain:\n  ret %JrgStr { ptr @.tbur.0, i64 7 }\n}\n";
        format!("{}{} ]\n{}{}{} ]\n{}{}", konst, tampil, bt, lain, nama, bn, lain)
    }

    /// Array/dict keluar dari kotak sebagai `tujuan`: kata-tag yang sama dibaca langsung, yang
    /// lain diubah `jrg_any_ubah` (O(n)) atau gagal saat jalan dengan menyebut tipe aslinya.
    pub(crate) fn buka_agregat(&mut self, v: &Val, tujuan: &JrgType, kata: i32, pola: Option<&str>) -> Val {
        let slot = self.alloca_typed("anyag.", &JrgType::Any);
        self.emit(format!("store %JrgAny {}, ptr {}", v.text, slot));
        let tp = self.fresh("anyt.");
        self.emit(format!("{} = getelementptr %JrgAny, ptr {}, i32 0, i32 0", tp, slot));
        let w = self.fresh("anyw.");
        self.emit(format!("{} = load i32, ptr {}", w, tp));
        let cocok = self.fresh("anyc.");
        self.emit(format!("{} = icmp eq i32 {}, {}", cocok, w, kata));
        let lty = tujuan.llvm_ty();
        let hasil = self.alloca_raw("anyh.", &lty, Some(8));
        let (cepat, lambat, gab) = (self.fresh_label("anyag.cepat."), self.fresh_label("anyag.ubah."), self.fresh_label("anyag.gab."));
        self.terminate(format!("br i1 {}, label %{}, label %{}, !prof !1", cocok, cepat, lambat));

        self.start_block(cepat);
        let mp = self.fresh("anym.");
        self.emit(format!("{} = getelementptr %JrgAny, ptr {}, i32 0, i32 1", mp, slot));
        let r = self.fresh("anyv.");
        self.emit(format!("{} = load {}, ptr {}", r, lty, mp));
        self.emit(format!("store {} {}, ptr {}", lty, r, hasil));
        self.terminate(format!("br label %{}", gab));

        self.start_block(lambat);
        let bawaan = format!(
            "nilai bertipe `\u{1}` tidak bisa mengisi tempat yang bertipe `{}` — di backend `--emit-llvm` \
             tipe sebuah tempat tetap (interpreter dan `--vm` menyimpan tipe bersama nilainya)", nama_isi(tujuan));
        let teks = self.intern_string(pola.unwrap_or(&bawaan));
        let (pp, pl) = self.split_str(&teks);
        let keluar = self.alloca_typed("anyu.", &JrgType::Any);
        self.ensure_extern("declare void @jrg_any_ubah(ptr, i32, ptr, ptr, i64)", "jrg_any_ubah");
        self.emit(format!("call void @jrg_any_ubah(ptr {}, i32 {}, ptr {}, ptr {}, i64 {})", slot, kata, keluar, pp, pl));
        let mp2 = self.fresh("anym.");
        self.emit(format!("{} = getelementptr %JrgAny, ptr {}, i32 0, i32 1", mp2, keluar));
        let r2 = self.fresh("anyv.");
        self.emit(format!("{} = load {}, ptr {}", r2, lty, mp2));
        self.emit(format!("store {} {}, ptr {}", lty, r2, hasil));
        self.terminate(format!("br label %{}", gab));

        self.start_block(gab);
        let h = self.fresh("anyhv.");
        self.emit(format!("{} = load {}, ptr {}", h, lty, hasil));
        Val { text: h, ty: tujuan.clone() }
    }

    /// (kata-tag penuh, penunjuk muatan) sebuah kotak bertipe buram.
    pub(crate) fn bagian_buram(&mut self, v: &Val) -> (String, String) {
        let slot = self.alloca_typed("anybg.", &JrgType::Any);
        self.emit(format!("store %JrgAny {}, ptr {}", v.text, slot));
        let w = self.fresh("anyw.");
        self.emit(format!("{} = load i32, ptr {}", w, slot));
        let mp = self.fresh("anym.");
        self.emit(format!("{} = getelementptr %JrgAny, ptr {}, i32 0, i32 1", mp, slot));
        let p = self.fresh("anybp.");
        self.emit(format!("{} = load ptr, ptr {}", p, mp));
        (w, p)
    }

    /// Tag sebuah kotak, sebagai `i32` — 8 bit bawah kata-tagnya.
    pub fn tag_any(&mut self, v: &Val) -> Val {
        let slot = self.alloca_typed("anytag.", &JrgType::Any);
        self.emit(format!("store %JrgAny {}, ptr {}", v.text, slot));
        let tp = self.fresh("anyt.");
        self.emit(format!("{} = getelementptr %JrgAny, ptr {}, i32 0, i32 0", tp, slot));
        let w = self.fresh("anytw.");
        self.emit(format!("{} = load i32, ptr {}", w, tp));
        let r = self.fresh("anytv.");
        self.emit(format!("{} = and i32 {}, 255", r, w));
        Val { text: r, ty: JrgType::I32 }
    }

    /// Badan `@jrg_tampil_kotak(ptr)`: array/dict di dalam kotak, dijelajahi `jrg_tampil_lukis` (C, tanpa
    /// rekursi — dulu satu bingkai IR per tingkat, 20 ribu tingkat kehabisan stack); daunnya `@jrg_tampil_daun`.
    pub(crate) fn pancarkan_tampil_kotak(&mut self) -> Result<(), String> {
        self.mulai_fungsi_kosong(JrgType::Str);
        self.ensure_extern("declare void @jrg_tampil_lukis(ptr, ptr, ptr, i64, ptr, ptr)", "jrg_tampil_lukis");
        let pola = self.intern_string("mencetak array/dict berisi tipe ini (`\u{1}`) dari tempat campur tipe belum didukung backend --emit-llvm");
        let (pp, pl) = (self.fresh("tkpp."), self.fresh("tkpl."));
        self.emit(format!("{} = extractvalue %JrgStr {}, 0", pp, pola.text));
        self.emit(format!("{} = extractvalue %JrgStr {}, 1", pl, pola.text));
        let (op, ol) = (self.alloca_raw("tkop.", "ptr", Some(8)), self.alloca_raw("tkol.", "i64", Some(8)));
        self.emit(format!("call void @jrg_tampil_lukis(ptr %k, ptr @jrg_tampil_daun, ptr {}, i64 {}, ptr {}, ptr {})",
                          pp, pl, op, ol));
        let (sp, sl) = (self.fresh("tksp."), self.fresh("tksl."));
        self.emit(format!("{} = load ptr, ptr {}", sp, op));
        self.emit(format!("{} = load i64, ptr {}", sl, ol));
        let (t0, t1) = (self.fresh("tks0."), self.fresh("tks1."));
        self.emit(format!("{} = insertvalue %JrgStr undef, ptr {}, 0", t0, sp));
        self.emit(format!("{} = insertvalue %JrgStr {}, i64 {}, 1", t1, t0, sl));
        self.emit_return(&Val { text: t1, ty: JrgType::Str }, &JrgType::Str);
        let badan = self.take_function_body();
        self.tambah_definisi(format!(
            "define internal %JrgStr @jrg_tampil_kotak(ptr %k) nounwind {{\n{}}}\n", badan));
        self.selesai_fungsi_kosong();
        // Daun: nilai bukan array/dict, dicetak lewat jalur yang sama dengan kotak telanjang.
        self.mulai_fungsi_kosong(JrgType::Unit);
        let nol = Span { lo: crate::lexer::BytePos(0), hi: crate::lexer::BytePos(0), file_id: 0 };
        let v = self.load_place("%k", &JrgType::Any);
        // Galat di daun memakai situs pemanggil `jrg_tampil_kotak`, bukan situs nol.
        let lama = std::mem::replace(&mut self.warisi_situs, true);
        let teks = self.tampilan_any(&v, nol);
        self.warisi_situs = lama;
        let teks = teks?;
        let (sp, sl) = (self.fresh("tdsp."), self.fresh("tdsl."));
        self.emit(format!("{} = extractvalue %JrgStr {}, 0", sp, teks.text));
        self.emit(format!("{} = extractvalue %JrgStr {}, 1", sl, teks.text));
        self.emit(format!("store ptr {}, ptr %op", sp));
        self.emit(format!("store i64 {}, ptr %ol", sl));
        self.terminate("ret void".to_string());
        let badan = self.take_function_body();
        self.tambah_definisi(format!(
            "define internal void @jrg_tampil_daun(ptr %k, ptr %op, ptr %ol) nounwind {{\n{}}}\n", badan));
        self.selesai_fungsi_kosong();
        Ok(())
    }

    /// Badan `@jrg_sama_daun(ptr, ptr) -> i8`: `==` dua kotak lewat jalur kotak biasa.
    pub(crate) fn pancarkan_sama_daun(&mut self) -> Result<(), String> {
        self.mulai_fungsi_kosong(JrgType::Bool);
        let nol = Span { lo: crate::lexer::BytePos(0), hi: crate::lexer::BytePos(0), file_id: 0 };
        let (a, b) = (self.load_place("%a", &JrgType::Any), self.load_place("%b", &JrgType::Any));
        let slot = self.alloca_raw("sdslot.", "i8", Some(1));
        self.emit(format!("store i8 1, ptr {}", slot));
        let lama = std::mem::replace(&mut self.warisi_situs, true);
        let r = self.kumpul_sama(&slot, &JrgType::Any, &a.text, &b.text, nol);
        self.warisi_situs = lama;
        r?;
        let r = self.fresh("sdr.");
        self.emit(format!("{} = load i8, ptr {}", r, slot));
        self.terminate(format!("ret i8 {}", r));
        let badan = self.take_function_body();
        self.tambah_definisi(format!(
            "define internal i8 @jrg_sama_daun(ptr %a, ptr %b) {{\n{}}}\n", badan));
        self.selesai_fungsi_kosong();
        Ok(())
    }
}

/// `DictCampur` dilihat sebagai dict biasa bernilai `Any`.
pub fn samakan_dict(v: &Val) -> Val {
    match &v.ty {
        JrgType::DictCampur(_) =>
            Val { text: v.text.clone(), ty: JrgType::Dict(Box::new(JrgType::Any)) },
        _ => v.clone(),
    }
}

/// Bentuk tipe yang sama, untuk tempat yang cuma memegang tipenya.
pub fn samakan_tipe(t: &JrgType) -> JrgType {
    match t {
        JrgType::DictCampur(_) => JrgType::Dict(Box::new(JrgType::Any)),
        _ => t.clone(),
    }
}

impl Codegen {
    /// Cetak isi sebuah kotak, dengan golongannya dibaca saat jalan.
    pub fn tampilan_any(&mut self, v: &Val, span: Span) -> Result<Val, String> {
        let tag = self.tag_any(v);
        let slot = self.alloca_typed("anystr.", &JrgType::Str);

        let l_nil = self.fresh_label("anyd.nil.");
        let l_bool = self.fresh_label("anyd.bool.");
        let l_int = self.fresh_label("anyd.int.");
        let l_flt = self.fresh_label("anyd.flt.");
        let l_f32 = self.fresh_label("anyd.f32.");
        let l_f128 = self.fresh_label("anyd.f128.");
        let l_rune = self.fresh_label("anyd.rune.");
        let l_str = self.fresh_label("anyd.str.");
        let l_tolak = self.fresh_label("anyd.tolak.");
        let l_unit = self.fresh_label("anyd.unit.");
        let l_agr = self.fresh_label("anyd.agr.");
        let l_bur = self.fresh_label("anyd.bur.");
        let l_gab = self.fresh_label("anyd.gab.");
        self.terminate(format!(
            "switch i32 {}, label %{} [ i32 {}, label %{} i32 {}, label %{} \
             i32 {}, label %{} i32 {}, label %{} i32 {}, label %{} i32 {}, label %{} \
             i32 {}, label %{} i32 {}, label %{} i32 {}, label %{} i32 {}, label %{}{} ]",
            tag.text, l_tolak,
            TAG_NIL, l_nil, TAG_BOOL, l_bool, TAG_INT, l_int,
            TAG_FLOAT, l_flt, TAG_RUNE, l_rune, TAG_STR, l_str,
            TAG_UNIT, l_unit, TAG_SLICE, l_agr, TAG_DICT, l_agr, TAG_BURAM, l_bur,
            kasus_f32(&l_f32) + &kasus_f128(&l_f128)));

        let mut daftar = vec![
            (l_nil, JrgType::Nil), (l_bool, JrgType::Bool), (l_int, JrgType::int_bawaan()),
            (l_flt, JrgType::F64), (l_rune, JrgType::Rune), (l_str, JrgType::Str),
        ];
        if crate::interpreter::konversi::f32_sungguhan() { daftar.push((l_f32, JrgType::F32)); }
        if crate::interpreter::konversi::f128_diterima() { daftar.push((l_f128, JrgType::F128)); }
        for (lbl, ty) in daftar {
            self.start_block(lbl);
            let isi = self.buka_any(v, &ty, span)?;
            let teks = self.build_display_str(&isi)?;
            self.emit(format!("store %JrgStr {}, ptr {}", teks.text, slot));
            self.terminate(format!("br label %{}", l_gab));
        }

        self.start_block(l_unit);
        let unit = self.intern_string("()");
        self.emit(format!("store %JrgStr {}, ptr {}", unit.text, slot));
        self.terminate(format!("br label %{}", l_gab));

        // Array dan dict dicetak di luar jalur: isinya bisa bersarang sedalam apa pun.
        self.start_block(l_agr);
        if !self.is_fn_emitted_or_queued("jrg_tampil_kotak") {
            self.tandai_fn_terpakai("jrg_tampil_kotak");
            self.antre_fn(super::codegen::KerjaFn::TampilKotak);
        }
        let tempat = self.alloca_typed("anyagp.", &JrgType::Any);
        self.emit(format!("store %JrgAny {}, ptr {}", v.text, tempat));
        let teks = self.fresh("anyagt.");
        self.emit(format!("{} = call %JrgStr @jrg_tampil_kotak(ptr {})", teks, tempat));
        self.emit(format!("store %JrgStr {}, ptr {}", teks, slot));
        self.terminate(format!("br label %{}", l_gab));

        // Tipe buram: pencetak per tipenya dipilih dari kata-tag (`@jrg_tampil_buram`).
        self.start_block(l_bur);
        let (w, p) = self.bagian_buram(v);
        self.pakai_buram = true;
        let tb = self.fresh("anybt.");
        self.emit(format!("{} = call %JrgStr @jrg_tampil_buram(i32 {}, ptr {})", tb, w, p));
        self.emit(format!("store %JrgStr {}, ptr {}", tb, slot));
        self.terminate(format!("br label %{}", l_gab));

        // Selain itu: nilai titipan milik `jrgc` (handle, struct) — tampilannya ditanyakan ke jembatan.
        self.start_block(l_tolak);
        let t = self.tanya_titipan(v, "::tampil");
        self.emit(format!("store %JrgStr {}, ptr {}", t.text, slot));
        self.terminate(format!("br label %{}", l_gab));

        self.start_block(l_gab);
        Ok(self.load_place(&slot, &JrgType::Str))
    }
}

impl Codegen {
    /// Isi sebuah kotak sebagai `f64`, dengan golongannya dibaca saat jalan.
    fn ke_f64_sesuai_tag(&mut self, v: &Val, tag: &Val, span: Span)
        -> Result<Val, String>
    {
        let adalah_int = self.fresh("f64ti.");
        self.emit(format!("{} = icmp eq i32 {}, {}", adalah_int, tag.text, TAG_INT));
        let slot = self.alloca_typed("f64s.", &JrgType::F64);
        let b_int = self.fresh_label("f64.int.");
        let b_flt = self.fresh_label("f64.flt.");
        let gab = self.fresh_label("f64.gab.");
        self.terminate(format!("br i1 {}, label %{}, label %{}", adalah_int, b_int, b_flt));

        self.start_block(b_int);
        let iv = self.buka_any(v, &JrgType::int_bawaan(), span)?;
        let fv = self.coerce_longgar(&iv, &JrgType::F64);
        self.emit(format!("store double {}, ptr {}", fv.text, slot));
        self.terminate(format!("br label %{}", gab));

        // Bukan `TAG_INT`: pecahan, atau buram `i128` (dibaca 128 bit lalu jadi pecahan).
        self.start_block(b_flt);
        let lebar = self.kotak_lebar(v);
        let (b_lbr, b_f) = (self.fresh_label("f64.lbr."), self.fresh_label("f64.f."));
        self.terminate(format!("br i1 {}, label %{}, label %{}", lebar, b_lbr, b_f));
        self.start_block(b_lbr);
        let w = self.buka_any(v, &JrgType::I128, span)?;
        let fw = self.coerce_longgar(&w, &JrgType::F64);
        self.emit(format!("store double {}, ptr {}", fw.text, slot));
        self.terminate(format!("br label %{}", gab));
        self.start_block(b_f);
        let fv2 = self.buka_any(v, &JrgType::F64, span)?;
        self.emit(format!("store double {}, ptr {}", fv2.text, slot));
        self.terminate(format!("br label %{}", gab));

        self.start_block(gab);
        Ok(self.load_place(&slot, &JrgType::F64))
    }

    /// Isi kotak bilangan sebagai `f32`: bulat lewat `sitofp` langsung ke `float`, pecahan dibulatkan dari payloadnya.
    fn ke_f32_sesuai_tag(&mut self, v: &Val, tag: &Val, span: Span) -> Result<Val, String> {
        let adalah_int = self.fresh("f32ti.");
        self.emit(format!("{} = icmp eq i32 {}, {}", adalah_int, tag.text, TAG_INT));
        let iv = self.buka_any(v, &JrgType::int_bawaan(), span)?;
        let i32v = self.coerce_longgar(&iv, &JrgType::F32);
        let fv = self.buka_any(v, &JrgType::F32, span)?;
        let r = self.fresh("f32s.");
        self.emit(format!("{} = select i1 {}, float {}, float {}", r, adalah_int, i32v.text, fv.text));
        Ok(Val { text: r, ty: JrgType::F32 })
    }

    /// `typeof` sebuah kotak — dibaca dari tagnya saat jalan.
    pub fn typeof_any(&mut self, v: &Val) -> Result<Val, String> {
        let tag = self.tag_any(v);
        let slot = self.alloca_typed("anyty.", &JrgType::Str);
        let gab = self.fresh_label("anyty.gab.");
        let bawaan = self.fresh_label("anyty.lain.");

        let golongan: Vec<(i32, JrgType)> = vec![
            (TAG_NIL, JrgType::Nil), (TAG_UNIT, JrgType::Unit),
            (TAG_BOOL, JrgType::Bool), (TAG_INT, JrgType::int_bawaan()),
            (TAG_FLOAT, JrgType::F64), (TAG_RUNE, JrgType::Rune),
            (TAG_STR, JrgType::Str),
            (TAG_SLICE, JrgType::Slice(Box::new(JrgType::lebar_mesin()))),
            (TAG_DICT, JrgType::Dict(Box::new(JrgType::lebar_mesin()))),
        ];
        let mut golongan = golongan;
        if crate::interpreter::konversi::f32_sungguhan() { golongan.push((TAG_F32, JrgType::F32)); }
        if crate::interpreter::konversi::f128_diterima() { golongan.push((TAG_F128, JrgType::F128)); }
        let label: Vec<String> = golongan.iter()
            .map(|(t, _)| self.fresh_label(&format!("anyty.{}.", t)))
            .collect();
        let kasus: Vec<String> = golongan.iter().zip(&label)
            .map(|((t, _), l)| format!("i32 {}, label %{}", t, l))
            .collect();
        self.terminate(format!(
            "switch i32 {}, label %{} [ {} ]", tag.text, bawaan, kasus.join(" ")));

        for ((_, ty), l) in golongan.iter().zip(&label) {
            self.start_block(l.clone());
            let nama = self.intern_string(&ty.nama_typeof());
            self.emit(format!("store %JrgStr {}, ptr {}", nama.text, slot));
            self.terminate(format!("br label %{}", gab));
        }

        // Tag di luar daftar hanya mungkin kalau kotaknya dipasang jalur yang
        // belum ada di sini — sebuah bug di kompilator ini, bukan di program
        // pemakainya. Digagalkan keras, bukan dijawab dengan nama yang salah.
        self.start_block(bawaan);
        // Tipe buram dijawab dari kata-tagnya; sisanya (titipan `jrgc`) ditanyakan ke jembatan.
        let adl = self.fresh("anytb.");
        self.emit(format!("{} = icmp eq i32 {}, {}", adl, tag.text, TAG_BURAM));
        let (l_b, l_t) = (self.fresh_label("anyty.bur."), self.fresh_label("anyty.titip."));
        self.terminate(format!("br i1 {}, label %{}, label %{}", adl, l_b, l_t));
        self.start_block(l_b);
        let (w, p) = self.bagian_buram(v);
        self.pakai_buram = true;
        let nb = self.fresh("anytn.");
        self.emit(format!("{} = call %JrgStr @jrg_typeof_buram(i32 {}, ptr {})", nb, w, p));
        self.emit(format!("store %JrgStr {}, ptr {}", nb, slot));
        self.terminate(format!("br label %{}", gab));
        self.start_block(l_t);
        let t = self.tanya_titipan(v, "::typeof");
        self.emit(format!("store %JrgStr {}, ptr {}", t.text, slot));
        self.terminate(format!("br label %{}", gab));

        self.start_block(gab);
        Ok(self.load_place(&slot, &JrgType::Str))
    }
}

impl Codegen {
    /// Operator aritmetika ketika salah satu sisinya sebuah kotak.
    pub fn arith_any(
        &mut self, op: &crate::parser::BinaryOp, lv: &Val, rv: &Val, span: Span,
    ) -> Result<Val, String> {
        // Sisi yang belum berupa kotak dikotak dulu, supaya cuma ada satu
        // bentuk yang perlu ditangani di bawah.
        let l = self.kotak_any(lv, span)?;
        let r = self.kotak_any(rv, span)?;
        let lt = self.tag_any(&l);
        let rt = self.tag_any(&r);

        let slot = self.alloca_typed("aany.", &JrgType::Any);
        let gab = self.fresh_label("aany.gab.");
        let l_str = self.fresh_label("aany.str.");
        let l_flt = self.fresh_label("aany.flt.");
        let l_int = self.fresh_label("aany.int.");
        let l_tolak = self.fresh_label("aany.tolak.");
        use crate::parser::BinaryOp as Op;
        let hitung = matches!(op, Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Rem | Op::Pow);
        if let Some(q) = if hitung { self.pakai_f128_bertag(&l, &r, &lt, &rt) } else { None } {
            let (ya, lanjut) = (self.fresh_label("aany.f128."), self.fresh_label("aany.bkn128."));
            self.terminate(format!("br i1 {}, label %{}, label %{}", q, ya, lanjut));
            self.start_block(ya);
            if let Some(h) = self.biner_any_f128(op, &l, &r, &lt, &rt, span)? {
                let kh = self.kotak_any(&h, span)?;
                self.emit(format!("store %JrgAny {}, ptr {}", kh.text, slot));
                self.terminate(format!("br label %{}", gab));
            }
            self.start_block(lanjut);
        }

        // String menang lebih dulu, di sisi mana pun ia berada: `"n=" + 5`
        // dan `5 + "=n"` dua-duanya penggabungan — diukur di acuannya.
        let ls = self.fresh("aanyls.");
        self.emit(format!("{} = icmp eq i32 {}, {}", ls, lt.text, TAG_STR));
        let rs = self.fresh("aanyrs.");
        self.emit(format!("{} = icmp eq i32 {}, {}", rs, rt.text, TAG_STR));
        let ada_str = self.fresh("aanyas.");
        self.emit(format!("{} = or i1 {}, {}", ada_str, ls, rs));

        // Float menang atas int, juga di sisi mana pun: `1 + 2.5` pecahan.
        let lf = self.fresh("aanylf.");
        self.emit(format!("{} = icmp eq i32 {}, {}", lf, lt.text, TAG_FLOAT));
        let lf = self.tag_pecahan(&lt, lf);
        let rf = self.fresh("aanyrf.");
        self.emit(format!("{} = icmp eq i32 {}, {}", rf, rt.text, TAG_FLOAT));
        let rf = self.tag_pecahan(&rt, rf);
        let ada_flt = self.fresh("aanyaf.");
        self.emit(format!("{} = or i1 {}, {}", ada_flt, lf, rf));

        // Bulat hanya kalau KEDUANYA bulat (bool dan rune bukan bilangan di
        // JRG — `'a' + 1` ditolak acuannya, jadi ia harus ditolak di sini
        // juga, bukan diam-diam dihitung sebagai angka).
        let li = self.fresh("aanyli.");
        self.emit(format!("{} = icmp eq i32 {}, {}", li, lt.text, TAG_INT));
        let ri = self.fresh("aanyri.");
        self.emit(format!("{} = icmp eq i32 {}, {}", ri, rt.text, TAG_INT));
        let dua_int = self.fresh("aanydi.");
        self.emit(format!("{} = and i1 {}, {}", dua_int, li, ri));

        // Pecahan cuma kalau sisi LAIN juga bilangan: dulu `[true, "x"][0] + 1.5` membaca bit kotaknya sebagai `double`
        // dan menjawab `1.5` (juga struct dan larik) — acuan menolak.
        let (ln, rn) = (self.kotak_bilangan(&l, &lt), self.kotak_bilangan(&r, &rt));
        let (dua_num, pakai_flt) = (self.fresh("aanydn."), self.fresh("aanypf."));
        self.emit(format!("{} = and i1 {}, {}", dua_num, ln, rn));
        self.emit(format!("{} = and i1 {}, {}", pakai_flt, dua_num, ada_flt));
        let cek_flt = self.fresh_label("aany.cekflt.");
        let cek_int = self.fresh_label("aany.cekint.");
        self.terminate(format!("br i1 {}, label %{}, label %{}", ada_str, l_str, cek_flt));
        self.start_block(cek_flt);
        self.terminate(format!("br i1 {}, label %{}, label %{}", pakai_flt, l_flt, cek_int));
        use crate::parser::BinaryOp;
        // `a + b` atas dua array bertag menyambung isinya (`c = c + [2]` sesudah `c` bertag).
        let l_arr = (*op == BinaryOp::Add).then(|| self.fresh_label("aany.arr."));
        self.start_block(cek_int);
        // Bulat lebar (buram `i128`) bersama bulat lain: dihitung di 128 bit (dulu "tidak bisa `+` antara `int` dan `int`").
        let l_lebar = self.fresh_label("aany.lebar.");
        let cek_lebar = self.fresh_label("aany.ceklbr.");
        let lebar_ok = self.dua_bulat_lebar(&l, &r, &lt, &rt);
        self.terminate(format!("br i1 {}, label %{}, label %{}", dua_int, l_int, cek_lebar));
        self.start_block(cek_lebar);
        match &l_arr {
            Some(la) => {
                let cek_arr = self.fresh_label("aany.cekarr.");
                self.terminate(format!("br i1 {}, label %{}, label %{}", lebar_ok, l_lebar, cek_arr));
                self.start_block(cek_arr);
                let (la_, ra_, dua) = (self.fresh("aanyla."), self.fresh("aanyra."), self.fresh("aanyda."));
                self.emit(format!("{} = icmp eq i32 {}, {}", la_, lt.text, TAG_SLICE));
                self.emit(format!("{} = icmp eq i32 {}, {}", ra_, rt.text, TAG_SLICE));
                self.emit(format!("{} = and i1 {}, {}", dua, la_, ra_));
                self.terminate(format!("br i1 {}, label %{}, label %{}", dua, la, l_tolak));
                self.start_block(la.clone());
                let isi = JrgType::Slice(Box::new(JrgType::Any));
                let a = self.buka_any(&l, &isi, span)?;
                let b = self.buka_any(&r, &isi, span)?;
                let h = self.sambung_slice(&a, &b, &JrgType::Any, span)?;
                let k = self.kotak_any(&h, span)?;
                self.emit(format!("store %JrgAny {}, ptr {}", k.text, slot));
                self.terminate(format!("br label %{}", gab));
            }
            None => self.terminate(format!("br i1 {}, label %{}, label %{}", lebar_ok, l_lebar, l_tolak)),
        }

        // ── Cabang BULAT LEBAR ──
        self.start_block(l_lebar);
        let la = self.buka_any(&l, &JrgType::I128, span)?;
        let ra = self.buka_any(&r, &JrgType::I128, span)?;
        let hasil = if *op == BinaryOp::Pow { self.pow_binop(&la, &ra, span)? } else { self.arith_binop(op, &la, &ra, span)? };
        let kotak = self.kotak_any(&hasil, span)?;
        self.emit(format!("store %JrgAny {}, ptr {}", kotak.text, slot));
        self.terminate(format!("br label %{}", gab));

        // ── Cabang STRING ──
        self.start_block(l_str);
        match op {
            BinaryOp::Add => {
                let lb = self.tampilan_any(&l, span)?;
                let rb = self.tampilan_any(&r, span)?;
                let h = self.str_concat(&lb, &rb)?;
                let k = self.kotak_any(&h, span)?;
                self.emit(format!("store %JrgAny {}, ptr {}", k.text, slot));
                self.terminate(format!("br label %{}", gab));
            }
            BinaryOp::Mul => {
                // `str * n` — sisi mana pun yang string. Yang bukan string
                // harus bulat; kalau bukan, itu kesalahan saat jalan.
                let kiri_str = self.fresh("aanyks.");
                self.emit(format!("{} = icmp eq i32 {}, {}", kiri_str, lt.text, TAG_STR));
                let bs = self.fresh_label("aany.mulok.");
                let bn = self.fresh_label("aany.multidak.");
                let ambil_kiri = self.fresh_label("aany.mulkiri.");
                let ambil_kanan = self.fresh_label("aany.mulkanan.");
                let slot_s = self.alloca_typed("aanyms.", &JrgType::Str);
                let slot_n = self.alloca_typed("aanymn.", &JrgType::int_bawaan());
                self.terminate(format!(
                    "br i1 {}, label %{}, label %{}", kiri_str, ambil_kiri, ambil_kanan));

                self.start_block(ambil_kiri);
                let sv = self.buka_any(&l, &JrgType::Str, span)?;
                let nt = self.fresh("aanymt.");
                self.emit(format!("{} = icmp eq i32 {}, {}", nt, rt.text, TAG_INT));
                self.emit(format!("store %JrgStr {}, ptr {}", sv.text, slot_s));
                let nv = self.buka_any(&r, &JrgType::int_bawaan(), span)?;
                self.emit(format!("store {} {}, ptr {}", JrgType::INT_LL, nv.text, slot_n));
                self.terminate(format!("br i1 {}, label %{}, label %{}", nt, bs, bn));

                self.start_block(ambil_kanan);
                let sv2 = self.buka_any(&r, &JrgType::Str, span)?;
                let nt2 = self.fresh("aanymt.");
                self.emit(format!("{} = icmp eq i32 {}, {}", nt2, lt.text, TAG_INT));
                self.emit(format!("store %JrgStr {}, ptr {}", sv2.text, slot_s));
                let nv2 = self.buka_any(&l, &JrgType::int_bawaan(), span)?;
                self.emit(format!("store {} {}, ptr {}", JrgType::INT_LL, nv2.text, slot_n));
                self.terminate(format!("br i1 {}, label %{}, label %{}", nt2, bs, bn));

                self.start_block(bs);
                let sv3 = self.load_place(&slot_s, &JrgType::Str);
                let nv3 = self.load_place(&slot_n, &JrgType::int_bawaan());
                let h = self.ulang_string(&sv3, &nv3)?;
                let k = self.kotak_any(&h, span)?;
                self.emit(format!("store %JrgAny {}, ptr {}", k.text, slot));
                self.terminate(format!("br label %{}", gab));

                self.start_block(bn);
                self.panik("`str * n` butuh n berupa bilangan bulat");
            }
            _ => self.panik_op_any(op, &l, &r, &lt),
        }

        // ── Cabang PECAHAN ──
        self.start_block(l_flt);
        // Operator bit atas pecahan gagal saat jalan, berkalimat acuan menurut jenis tiap sisi.
        if matches!(op, BinaryOp::BitAnd | BinaryOp::BitOr | BinaryOp::BitXor
            | BinaryOp::Shl | BinaryOp::Shr | BinaryOp::AndNot) {
            let sim = crate::interpreter::operator::simbol_biner(op);
            let pesan = |a: &str, b: &str| crate::interpreter::pesan_op_bit(sim, a, b);
            let (dua, kiri) = (self.fresh_label("aany.bitff."), self.fresh_label("aany.bitf."));
            let (fi, ifl) = (self.fresh_label("aany.bitfi."), self.fresh_label("aany.bitif."));
            let keduanya = self.fresh("aanybk.");
            self.emit(format!("{} = and i1 {}, {}", keduanya, lf, rf));
            self.terminate(format!("br i1 {}, label %{}, label %{}", keduanya, dua, kiri));
            self.start_block(dua);
            self.panik(&pesan("float", "float"));
            self.start_block(kiri);
            self.terminate(format!("br i1 {}, label %{}, label %{}", lf, fi, ifl));
            self.start_block(fi);
            self.panik(&pesan("float", "int"));
            self.start_block(ifl);
            self.panik(&pesan("int", "float"));
        } else {
        let lb = self.ke_f64_sesuai_tag(&l, &lt, span)?;
        let rb = self.ke_f64_sesuai_tag(&r, &rt, span)?;
        let hasil = if *op == BinaryOp::Pow { self.pow_binop(&lb, &rb, span)? } else { self.arith_binop(op, &lb, &rb, span)? };
        let kotak = self.kotak_any(&hasil, span)?;
        // Aturan A: `f32` bertemu `f32` atau bulat tetap `f32` (dihitung di `f64` lalu dibulatkan, tepat untuk + - * /).
        let kotak = if crate::interpreter::konversi::f32_sungguhan() {
            // Operand dibulatkan ke `f32` DULU (bulat lewat `sitofp float`), lalu dihitung di `float` — persis jalur
            // statis `naikkan_campuran`; lewat `f64` lalu dibulatkan beda untuk bulat di atas 2^24.
            let (l32, r32) = (self.ke_f32_sesuai_tag(&l, &lt, span)?, self.ke_f32_sesuai_tag(&r, &rt, span)?);
            let h32 = if *op == BinaryOp::Pow {
                let (a, b) = (self.coerce_longgar(&l32, &JrgType::F64), self.coerce_longgar(&r32, &JrgType::F64));
                let h = self.pow_binop(&a, &b, span)?;
                self.coerce_longgar(&h, &JrgType::F32)
            } else { self.arith_binop(op, &l32, &r32, span)? };
            let k32 = self.kotak_any(&h32, span)?;
            let c = self.hasil_f32_bertag(&lt, &rt);
            let r = self.fresh("aanyk.");
            self.emit(format!("{} = select i1 {}, %JrgAny {}, %JrgAny {}", r, c, k32.text, kotak.text));
            Val { text: r, ty: JrgType::Any }
        } else { kotak };
        self.emit(format!("store %JrgAny {}, ptr {}", kotak.text, slot));
        self.terminate(format!("br label %{}", gab));
        }

        // ── Cabang BULAT ──
        //
        // Dimasuki hanya kalau KEDUA tagnya bulat, jadi tidak ada konversi.
        self.start_block(l_int);
        let lb = self.buka_any(&l, &JrgType::int_bawaan(), span)?;
        let rb = self.buka_any(&r, &JrgType::int_bawaan(), span)?;
        if *op == BinaryOp::Pow {
            // Eksponen negatif menjawab pecahan, seperti acuan; selain itu pangkat bulat berperiksa.
            let (neg, pos, c) = (self.fresh_label("aany.pown."), self.fresh_label("aany.powp."), self.fresh("aanypn."));
            self.emit(format!("{} = icmp slt {} {}, 0", c, JrgType::INT_LL, rb.text));
            self.terminate(format!("br i1 {}, label %{}, label %{}", c, neg, pos));
            self.start_block(neg);
            let (fl, fr) = (self.coerce_longgar(&lb, &JrgType::F64), self.coerce_longgar(&rb, &JrgType::F64));
            let h = self.pow_binop(&fl, &fr, span)?;
            let k = self.kotak_any(&h, span)?;
            self.emit(format!("store %JrgAny {}, ptr {}", k.text, slot));
            self.terminate(format!("br label %{}", gab));
            self.start_block(pos);
        }
        let hasil = if *op == BinaryOp::Pow { self.pow_binop(&lb, &rb, span)? } else { self.arith_binop(op, &lb, &rb, span)? };
        let kotak = self.kotak_any(&hasil, span)?;
        self.emit(format!("store %JrgAny {}, ptr {}", kotak.text, slot));
        self.terminate(format!("br label %{}", gab));

        self.start_block(l_tolak);
        self.panik_op_any(op, &l, &r, &lt);

        self.start_block(gab);
        Ok(self.load_place(&slot, &JrgType::Any))
    }


}

impl Codegen {
    /// Gagal dengan kalimat acuan `pesan_op_biner`, kedua tipenya dibaca dari tag saat jalan.
    fn panik_op_any(&mut self, op: &crate::parser::BinaryOp, l: &Val, r: &Val, lt: &Val) {
        use super::codegen_konversi::{Cetak, PENANDA};
        let sim = crate::interpreter::operator::simbol_biner(op);
        let Ok(tl) = self.typeof_any(l) else { return self.panik(&crate::interpreter::pesan_op_biner(sim, "nilai", "nilai")) };
        let Ok(tr) = self.typeof_any(r) else { return self.panik(&crate::interpreter::pesan_op_biner(sim, "nilai", "nilai")) };
        // `"%d" % 5`: acuan punya kalimat sendiri untuk teks di kiri `%`.
        if sim == "%" {
            let (ya, tidak, c) = (self.fresh_label("popa.str."), self.fresh_label("popa.lain."), self.fresh("popa."));
            self.emit(format!("{} = icmp eq i32 {}, {}", c, lt.text, TAG_STR));
            self.terminate(format!("br i1 {}, label %{}, label %{}", c, ya, tidak));
            self.start_block(ya);
            self.panik_sisip(&crate::interpreter::pesan_op_biner("%", "string", PENANDA), &Cetak::Teks(tr.clone()));
            self.start_block(tidak);
        }
        let pola = crate::interpreter::pesan_op_biner(sim, "\u{E001}", "\u{E002}");
        let (pre, sisa) = pola.split_once('\u{E001}').unwrap_or((&pola, ""));
        let (mid, suf) = sisa.split_once('\u{E002}').unwrap_or((sisa, ""));
        let rakit = |cg: &mut Self| -> Result<Val, String> {
            let (a, b, c) = (cg.intern_string(pre), cg.intern_string(mid), cg.intern_string(suf));
            let x = cg.str_concat(&a, &tl)?;
            let x = cg.str_concat(&x, &b)?;
            let x = cg.str_concat(&x, &tr)?;
            cg.str_concat(&x, &c)
        };
        match rakit(self) {
            Ok(pesan) => self.panik_sisip(PENANDA, &Cetak::Teks(pesan)),
            Err(_) => self.panik(&crate::interpreter::pesan_op_biner(sim, "nilai", "nilai")),
        }
    }

    /// `<` `<=` `>` `>=` ketika salah satu sisinya sebuah kotak.
    pub fn urut_any(
        &mut self, op: &crate::parser::BinaryOp, lv: &Val, rv: &Val, span: Span,
    ) -> Result<Val, String> {
        let l = self.kotak_any(lv, span)?;
        let r = self.kotak_any(rv, span)?;
        let lt = self.tag_any(&l);
        let rt = self.tag_any(&r);

        let slot = self.alloca_typed("uany.", &JrgType::Bool);
        let gab = self.fresh_label("uany.gab.");
        let b_str = self.fresh_label("uany.str.");
        let b_flt = self.fresh_label("uany.flt.");
        let b_int = self.fresh_label("uany.int.");
        let b_tolak = self.fresh_label("uany.tolak.");
        if let Some(q) = self.pakai_f128_bertag(&l, &r, &lt, &rt) {
            let (ya, lanjut) = (self.fresh_label("uany.f128."), self.fresh_label("uany.bkn128."));
            self.terminate(format!("br i1 {}, label %{}, label %{}", q, ya, lanjut));
            self.start_block(ya);
            if let Some(h) = self.biner_any_f128(op, &l, &r, &lt, &rt, span)? {
                self.emit(format!("store i8 {}, ptr {}", h.text, slot));
                self.terminate(format!("br label %{}", gab));
            }
            self.start_block(lanjut);
        }

        let ls = self.fresh("uanyls.");
        self.emit(format!("{} = icmp eq i32 {}, {}", ls, lt.text, TAG_STR));
        let rs = self.fresh("uanyrs.");
        self.emit(format!("{} = icmp eq i32 {}, {}", rs, rt.text, TAG_STR));
        let dua_str = self.fresh("uanyds.");
        self.emit(format!("{} = and i1 {}, {}", dua_str, ls, rs));

        let lf = self.fresh("uanylf.");
        self.emit(format!("{} = icmp eq i32 {}, {}", lf, lt.text, TAG_FLOAT));
        let rf = self.fresh("uanyrf.");
        self.emit(format!("{} = icmp eq i32 {}, {}", rf, rt.text, TAG_FLOAT));
        let ada_flt = self.fresh("uanyaf.");
        self.emit(format!("{} = or i1 {}, {}", ada_flt, lf, rf));
        let li = self.fresh("uanyli.");
        self.emit(format!("{} = icmp eq i32 {}, {}", li, lt.text, TAG_INT));
        let ri = self.fresh("uanyri.");
        self.emit(format!("{} = icmp eq i32 {}, {}", ri, rt.text, TAG_INT));
        let lnum = self.kotak_bilangan(&l, &lt);
        let rnum = self.kotak_bilangan(&r, &rt);
        let dua_num = self.fresh("uanydn.");
        self.emit(format!("{} = and i1 {}, {}", dua_num, lnum, rnum));
        let dua_int = self.fresh("uanydi.");
        self.emit(format!("{} = and i1 {}, {}", dua_int, li, ri));
        let pakai_flt = self.fresh("uanypf.");
        self.emit(format!("{} = and i1 {}, {}", pakai_flt, dua_num, ada_flt));

        let cek_num = self.fresh_label("uany.ceknum.");
        let cek_int = self.fresh_label("uany.cekint.");
        self.terminate(format!("br i1 {}, label %{}, label %{}", dua_str, b_str, cek_num));
        self.start_block(cek_num);
        self.terminate(format!("br i1 {}, label %{}, label %{}", pakai_flt, b_flt, cek_int));
        self.start_block(cek_int);
        let b_lebar = self.fresh_label("uany.lebar.");
        let cek_lebar = self.fresh_label("uany.ceklbr.");
        let lebar_ok = self.dua_bulat_lebar(&l, &r, &lt, &rt);
        self.terminate(format!("br i1 {}, label %{}, label %{}", dua_int, b_int, cek_lebar));
        self.start_block(cek_lebar);
        self.terminate(format!("br i1 {}, label %{}, label %{}", lebar_ok, b_lebar, b_tolak));

        // Bulat lebar (buram `i128`) lawan bulat: dibandingkan di 128 bit.
        self.start_block(b_lebar);
        let la = self.buka_any(&l, &JrgType::I128, span)?;
        let ra = self.buka_any(&r, &JrgType::I128, span)?;
        let h = self.cmp_binop_pub_entry(op, &la, &ra, span)?;
        self.emit(format!("store i8 {}, ptr {}", h.text, slot));
        self.terminate(format!("br label %{}", gab));

        self.start_block(b_str);
        let lsv = self.buka_any(&l, &JrgType::Str, span)?;
        let rsv = self.buka_any(&r, &JrgType::Str, span)?;
        let h = self.cmp_binop_pub_entry(op, &lsv, &rsv, span)?;
        self.emit(format!("store i8 {}, ptr {}", h.text, slot));
        self.terminate(format!("br label %{}", gab));

        self.start_block(b_flt);
        let lfv = self.ke_f64_sesuai_tag(&l, &lt, span)?;
        let rfv = self.ke_f64_sesuai_tag(&r, &rt, span)?;
        let h = self.cmp_binop_pub_entry(op, &lfv, &rfv, span)?;
        self.emit(format!("store i8 {}, ptr {}", h.text, slot));
        self.terminate(format!("br label %{}", gab));

        self.start_block(b_int);
        let liv = self.buka_any(&l, &JrgType::int_bawaan(), span)?;
        let riv = self.buka_any(&r, &JrgType::int_bawaan(), span)?;
        let h = self.cmp_binop_pub_entry(op, &liv, &riv, span)?;
        self.emit(format!("store i8 {}, ptr {}", h.text, slot));
        self.terminate(format!("br label %{}", gab));

        // Sisanya (array bertag leksikografis, bool, rune; yang tak sebanding gagal dengan kalimat acuan).
        self.start_block(b_tolak);
        let pv = self.intern_string(&crate::interpreter::pesan_banding("\u{1}", "\u{2}"));
        let (pp, pl) = self.split_str(&pv);
        self.ensure_extern("declare i32 @jrg_banding_any(ptr, ptr, ptr, i64, i32)", "jrg_banding_any");
        let (ta, tb) = (self.alloca_typed("uanya.", &JrgType::Any), self.alloca_typed("uanyb.", &JrgType::Any));
        self.emit(format!("store %JrgAny {}, ptr {}", l.text, ta));
        self.emit(format!("store %JrgAny {}, ptr {}", r.text, tb));
        let (h, c) = (self.fresh("uanyh."), self.fresh("uanyc."));
        self.emit(format!("{} = call i32 @jrg_banding_any(ptr {}, ptr {}, ptr {}, i64 {}, i32 1)", h, ta, tb, pp, pl));
        let pred = match op { crate::parser::BinaryOp::Lt => "slt", crate::parser::BinaryOp::Le => "sle",
                              crate::parser::BinaryOp::Gt => "sgt", _ => "sge" };
        self.emit(format!("{} = icmp {} i32 {}, 0", c, pred, h));
        let c8 = self.from_i1(&c);
        self.emit(format!("store i8 {}, ptr {}", c8.text, slot));
        self.terminate(format!("br label %{}", gab));

        self.start_block(gab);
        Ok(self.load_place(&slot, &JrgType::Bool))
    }
}

/// Kasus `switch` untuk `TAG_F128` — kosong selama `f128` mati (IR tetap).
pub(crate) fn kasus_f128(label: &str) -> String {
    if crate::interpreter::konversi::f128_diterima() { format!(" i32 {}, label %{}", TAG_F128, label) } else { String::new() }
}

/// Kasus `switch` tambahan untuk `TAG_F32` ke label yang sama dengan pecahan — kosong selama sakelar mati (IR tetap).
fn kasus_f32(label: &str) -> String {
    if crate::interpreter::konversi::f32_sungguhan() { format!(" i32 {}, label %{}", TAG_F32, label) } else { String::new() }
}

impl Codegen {
    /// `i1` "kotak berisi pecahan": `adalah_float` (sudah `tag == TAG_FLOAT`) ditambah `TAG_F32` kalau sakelar hidup.
    /// `i1`: hasil aritmetika bertag ini `f32` — `f32` dengan `f32` atau bulat (aturan A); dengan `float` melebar.
    fn hasil_f32_bertag(&mut self, lt: &Val, rt: &Val) -> String {
        let t = |cg: &mut Codegen, tag: &Val, k: i32| { let r = cg.fresh("anyh."); cg.emit(format!("{} = icmp eq i32 {}, {}", r, tag.text, k)); r };
        let (l32, r32, li, ri) = (t(self, lt, TAG_F32), t(self, rt, TAG_F32), t(self, lt, TAG_INT), t(self, rt, TAG_INT));
        let (a, b, c, d, e) = (self.fresh("anyh."), self.fresh("anyh."), self.fresh("anyh."), self.fresh("anyh."), self.fresh("anyh."));
        self.emit(format!("{} = or i1 {}, {}", a, r32, ri));
        self.emit(format!("{} = and i1 {}, {}", b, l32, a));
        self.emit(format!("{} = and i1 {}, {}", c, r32, li));
        self.emit(format!("{} = or i1 {}, {}", d, b, c));
        self.emit(format!("{} = and i1 {}, true", e, d));
        e
    }

    pub(crate) fn tag_pecahan(&mut self, tag: &Val, adalah_float: String) -> String {
        if !crate::interpreter::konversi::f32_sungguhan() { return adalah_float; }
        let (f, r) = (self.fresh("anyf32."), self.fresh("anyfp."));
        self.emit(format!("{} = icmp eq i32 {}, {}", f, tag.text, TAG_F32));
        self.emit(format!("{} = or i1 {}, {}", r, adalah_float, f));
        r
    }
}
