// src/llvm/codegen_f128.rs — `f128` di LLVM (`JRG_F128=1`, P4.3): nilai `fp128` di IR, tiap operasinya panggilan
// `@jrg_f128_*_p` atas PENUNJUK (`pecahan128.c`, tampil di `pecahan.c`) — tidak pernah `fadd fp128`, jadi tanpa libgcc
// dan ABI-nya sama di semua sasaran. Rancangannya di `dokumentasi/src/llvm/rencana-pecahan-simd.md` (P4).

use super::codegen::{Codegen, Val};
use super::types::JrgType;
use crate::interpreter::konversi as k;
use crate::lexer::Span;
use crate::parser::BinaryOp;
use super::codegen_any::{TAG_F128, TAG_F32, TAG_FLOAT, TAG_INT};

/// Bit tanda `f128` sebagai konstanta `i128` IR (bertanda).
const BIT_TANDA: &str = "-170141183460469231731687303715884105728";

/// Konstanta `fp128` IR dari pola bit: `0xL` lalu 64 bit bawah, lalu 64 bit atas (format AsmWriter LLVM).
pub fn konstanta_f128(bit: u128) -> String {
    format!("0xL{:016X}{:016X}", bit as u64, (bit >> 64) as u64)
}

/// Literal pecahan ke `f128`, dibulatkan SEKALI dari teksnya (aturan L) lewat C yang sama dengan acuan.
pub fn literal_f128(v: f64, teks: Option<&str>) -> String {
    let t = teks.map(|t| t.replace('_', "")).unwrap_or_else(|| format!("{:e}", v));
    konstanta_f128(crate::pecahan_c::urai_f128(&t).unwrap_or_else(|| panic!("literal pecahan `{t}` tak terurai C")))
}

/// Pola bit `f128` sebuah bulat yang TEPAT terwakili (bit pentingnya paling banyak 113); `None` kalau tidak.
pub fn bit_bulat_tepat(n: i128) -> Option<u128> {
    let m = n.unsigned_abs();
    if m == 0 { return Some(if n < 0 { 1 << 127 } else { 0 }); }
    let puncak = 127 - m.leading_zeros();
    if puncak - m.trailing_zeros() >= 113 { return None; }
    let mantisa = if puncak <= 112 { m << (112 - puncak) } else { m >> (puncak - 112) } & ((1u128 << 112) - 1);
    Some(((n < 0) as u128) << 127 | ((16383 + puncak) as u128) << 112 | mantisa)
}

impl Codegen {
    fn tempat_f128(&mut self, v: &Val) -> String {
        let p = self.alloca_raw("f128.", "fp128", Some(16));
        self.emit(format!("store fp128 {}, ptr {}, align 16", v.text, p));
        p
    }

    fn muat_f128(&mut self, p: &str) -> Val {
        let r = self.fresh("f128.");
        self.emit(format!("{} = load fp128, ptr {}, align 16", r, p));
        Val { text: r, ty: JrgType::F128 }
    }

    /// Bilangan lain ke `f128`: pecahan tepat, bulat dibulatkan ke terdekat-genap (di atas 113 bit). `None` = bukan
    /// bilangan.
    pub(crate) fn ke_f128(&mut self, v: &Val) -> Option<Val> {
        let keluar = self.alloca_raw("f128.", "fp128", Some(16));
        match &v.ty {
            JrgType::F128 => return Some(v.clone()),
            t if t.is_int() && v.text.parse::<i128>().ok().and_then(bit_bulat_tepat).is_some() => {
                let bit = v.text.parse::<i128>().ok().and_then(bit_bulat_tepat).expect("diperiksa");
                return Some(Val { text: konstanta_f128(bit), ty: JrgType::F128 });
            }
            JrgType::F64 => {
                self.ensure_extern("declare void @jrg_f128_dari_f64_p(ptr, double)", "jrg_f128_dari_f64_p");
                self.emit(format!("call void @jrg_f128_dari_f64_p(ptr {}, double {})", keluar, v.text));
            }
            JrgType::F32 => {
                self.ensure_extern("declare void @jrg_f128_dari_f32_p(ptr, float)", "jrg_f128_dari_f32_p");
                self.emit(format!("call void @jrg_f128_dari_f32_p(ptr {}, float {})", keluar, v.text));
            }
            t if t.is_int() => {
                let bertanda = t.is_signed_int();
                let w = if t.int_bits() == Some(128) { v.text.clone() } else {
                    let r = self.fresh("f128w.");
                    self.emit(format!("{} = {} {} {} to i128", r, if bertanda { "sext" } else { "zext" }, t.llvm_ty(), v.text));
                    r
                };
                let p = self.alloca_raw("f128i.", "i128", Some(16));
                self.emit(format!("store i128 {}, ptr {}, align 16", w, p));
                let f = if bertanda { "jrg_f128_dari_i128_p" } else { "jrg_f128_dari_u128_p" };
                self.ensure_extern(&format!("declare void @{}(ptr, ptr)", f), f);
                self.emit(format!("call void @{}(ptr {}, ptr {})", f, keluar, p));
            }
            _ => return None,
        }
        Some(self.muat_f128(&keluar))
    }

    /// `f128` ke `f64`/`f32`, dibulatkan sekali ke terdekat-genap — HANYA dari konversi tertulis (`as`, `float()`).
    pub(crate) fn f128_sempit(&mut self, v: &Val, ke: &JrgType) -> Val {
        let p = self.tempat_f128(v);
        let (f, ll) = if *ke == JrgType::F32 { ("jrg_f128_ke_f32_p", "float") } else { ("jrg_f128_ke_f64_p", "double") };
        self.ensure_extern(&format!("declare {} @{}(ptr)", ll, f), f);
        let r = self.fresh("f128s.");
        self.emit(format!("{} = call {} @{}(ptr {})", r, ll, f, p));
        Val { text: r, ty: ke.clone() }
    }

    /// Urutan dua `f128` dari C: -1, 0, 1, atau 2 kalau ada NaN.
    pub(crate) fn banding_f128(&mut self, a: &Val, b: &Val) -> String {
        let (pa, pb) = (self.tempat_f128(a), self.tempat_f128(b));
        self.ensure_extern("declare i32 @jrg_f128_banding_p(ptr, ptr)", "jrg_f128_banding_p");
        let c = self.fresh("f128c.");
        self.emit(format!("{} = call i32 @jrg_f128_banding_p(ptr {}, ptr {})", c, pa, pb));
        c
    }

    /// Operator biner dengan sedikitnya satu sisi `f128`; sisi lain bilangan apa pun, dinaikkan ke `f128` (prinsip 4–5).
    pub(crate) fn biner_f128(&mut self, op: &BinaryOp, lv: &Val, rv: &Val, span: Span) -> Result<Val, String> {
        let tolak = |op: &BinaryOp| super::galat::tandai(span, crate::interpreter::pesan_op_biner(
            crate::interpreter::operator::simbol_biner(op), &lv.ty.nama_typeof(), &rv.ty.nama_typeof()));
        let (Some(a), Some(b)) = (self.ke_f128(lv), self.ke_f128(rv)) else { return Err(tolak(op)) };
        let f = match op {
            BinaryOp::Add => "jrg_f128_add_p", BinaryOp::Sub => "jrg_f128_sub_p",
            BinaryOp::Mul => "jrg_f128_mul_p", BinaryOp::Div => "jrg_f128_div_p",
            BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                let c = self.banding_f128(&a, &b);
                let h = self.fresh("f128b.");
                match op {
                    BinaryOp::Eq => self.emit(format!("{} = icmp eq i32 {}, 0", h, c)),
                    BinaryOp::Ne => self.emit(format!("{} = icmp ne i32 {}, 0", h, c)),
                    BinaryOp::Lt => self.emit(format!("{} = icmp eq i32 {}, -1", h, c)),
                    BinaryOp::Gt => self.emit(format!("{} = icmp eq i32 {}, 1", h, c)),
                    // -1, 0 → 0, 1 setelah +1; 1 dan NaN (2) tidak.
                    BinaryOp::Le => {
                        let g = self.fresh("f128b.");
                        self.emit(format!("{} = add i32 {}, 1", g, c));
                        self.emit(format!("{} = icmp ult i32 {}, 2", h, g));
                    }
                    _ => self.emit(format!("{} = icmp ult i32 {}, 2", h, c)),
                }
                return Ok(self.from_i1(&h));
            }
            BinaryOp::Rem | BinaryOp::Pow => {
                let apa = if *op == BinaryOp::Rem { "%" } else { "**" };
                return Err(super::galat::tandai(span, k::pesan_f128_belum(apa)));
            }
            _ => return Err(tolak(op)),
        };
        let (pa, pb) = (self.tempat_f128(&a), self.tempat_f128(&b));
        let keluar = self.alloca_raw("f128.", "fp128", Some(16));
        self.ensure_extern(&format!("declare void @{}(ptr, ptr, ptr)", f), f);
        self.emit(format!("call void @{}(ptr {}, ptr {}, ptr {})", f, keluar, pa, pb));
        Ok(self.muat_f128(&keluar))
    }

    /// `-x` tepat: bit tanda dibalik (juga untuk NaN dan nol).
    pub(crate) fn negasi_f128(&mut self, v: &Val) -> Val {
        let (i, x, r) = (self.fresh("f128n."), self.fresh("f128n."), self.fresh("f128n."));
        self.emit(format!("{} = bitcast fp128 {} to i128", i, v.text));
        self.emit(format!("{} = xor i128 {}, {}", x, i, BIT_TANDA));
        self.emit(format!("{} = bitcast i128 {} to fp128", r, x));
        Val { text: r, ty: JrgType::F128 }
    }

    /// Kebenaran seperti pecahan lain: nol (±0) dan NaN salah, selain itu benar.
    pub(crate) fn benar_f128(&mut self, v: &Val) -> Val {
        let nol = Val { text: konstanta_f128(0), ty: JrgType::F128 };
        let c = self.banding_f128(v, &nol);
        let (a, h) = (self.fresh("f128t."), self.fresh("f128t."));
        self.emit(format!("{} = and i32 {}, 1", a, c));
        self.emit(format!("{} = icmp ne i32 {}, 0", h, a));
        self.from_i1(&h)
    }

    pub(crate) fn cetak_f128(&mut self, v: &Val, se: &str) {
        let p = self.tempat_f128(v);
        self.ensure_extern("declare void @jrg_print_f128(ptr, i32)", "jrg_print_f128");
        self.emit(format!("call void @jrg_print_f128(ptr {}, i32 {})", p, se));
    }

    pub(crate) fn teks_f128(&mut self, v: &Val) -> Result<Val, String> {
        let p = self.tempat_f128(v);
        let outp = self.alloca_raw("f128sp.", "ptr", None);
        let outl = self.alloca_raw("f128sl.", "i64", None);
        self.ensure_extern("declare void @jrg_f128_to_str(ptr, ptr, ptr)", "jrg_f128_to_str");
        self.emit(format!("call void @jrg_f128_to_str(ptr {}, ptr {}, ptr {})", p, outp, outl));
        self.join_str(&outp, &outl)
    }

    /// Koersi yang menyentuh `f128` (dari `coerce`). Tempat `f128` melebarkan pecahan lain tepat dan menerima bulat
    /// yang TEPAT (bulat yang tidak tepat gagal keras, aturan `f32`); `f128` keluar cuma ke `bool` (kebenaran).
    pub(crate) fn koersi_f128(&mut self, v: &Val, target: &JrgType) -> Option<Val> {
        let tolak = |cg: &mut Self, pesan: String| {
            cg.lapor_koersi(pesan);
            Val { text: "undef".to_string(), ty: target.clone() }
        };
        if v.ty == JrgType::Never { return None; }
        // Tempat bertag (`TAG_F128`): masuk dikotak; keluar ke `f128` cuma dari kotak `f128`, diperiksa saat jalan seperti
        // `float` (`buka_terperiksa`).
        if *target == JrgType::Any { return None; }
        if v.ty == JrgType::Any { return self.buka_terperiksa(v, target); }
        if v.ty == JrgType::F128 {
            return Some(match target {
                // Pintu `float` lain (`math::` dsb.) yang memakai koersi longgar TIDAK menyempitkan diam-diam.
                JrgType::Bool if self.koersi_longgar => self.benar_f128(v),
                _ => tolak(self, super::codegen_access::pesan_ganti_jenis("f128", &target.nama_typeof())),
            });
        }
        // `target` = `f128`
        if v.ty.is_float() { return self.ke_f128(v); }
        if v.ty.is_int() {
            if self.koersi_longgar || v.ty.int_bits().is_some_and(|b| b <= 64) { return self.ke_f128(v); }
            return Some(self.bulat_ke_f128_tepat(v));
        }
        Some(tolak(self, super::codegen_access::pesan_ganti_jenis(&v.ty.nama_typeof(), "f128")))
    }

    /// Bulat 128 bit ke tempat `f128`: tepat kalau bit pentingnya paling banyak 113 (mantisa `f128`); selain itu gagal
    /// keras saat jalan, kalimat `pesan_bulat_tak_tepat` (keluarga `f32`).
    fn bulat_ke_f128_tepat(&mut self, v: &Val) -> Val {
        if v.text.parse::<i128>().ok().and_then(bit_bulat_tepat).is_some() { return self.ke_f128(v).expect("bulat"); }
        let f = self.ke_f128(v).expect("bulat");
        let m = if v.ty.is_signed_int() {
            let (neg, min, pilih) = (self.fresh("bft."), self.fresh("bft."), self.fresh("bft."));
            self.emit(format!("{} = icmp slt i128 {}, 0", neg, v.text));
            self.emit(format!("{} = sub i128 0, {}", min, v.text));
            self.emit(format!("{} = select i1 {}, i128 {}, i128 {}", pilih, neg, min, v.text));
            pilih
        } else { v.text.clone() };
        self.ensure_extern("declare i128 @llvm.ctlz.i128(i128, i1)", "llvm.ctlz.i128");
        self.ensure_extern("declare i128 @llvm.cttz.i128(i128, i1)", "llvm.cttz.i128");
        let (lz, tz, a, gagal) = (self.fresh("bft."), self.fresh("bft."), self.fresh("bft."), self.fresh("bft."));
        self.emit(format!("{} = call i128 @llvm.ctlz.i128(i128 {}, i1 false)", lz, m));
        self.emit(format!("{} = call i128 @llvm.cttz.i128(i128 {}, i1 false)", tz, m));
        self.emit(format!("{} = add i128 {}, {}", a, lz, tz));
        // bit penting = 128 − lz − tz > 113 ⇔ lz + tz < 15 (nol: 256, lolos)
        self.emit(format!("{} = icmp ult i128 {}, 15", gagal, a));
        let (vv, ff) = (v.clone(), f.clone());
        self.gagal_bila(&gagal, |cg| cg.panik_bulat_tak_tepat(&vv, &ff, "f128"));
        f
    }

    /// Kalimat `pesan_bulat_tak_tepat` dengan dua angka UTUH (seperti acuan, tanpa `kutip`): dirakit saat jalan dan
    /// diserahkan ke `jrg_panic`. Dipakai tempat `f32` dan `f128`.
    pub(crate) fn panik_bulat_tak_tepat(&mut self, bulat: &Val, hasil: &Val, tipe: &str) {
        let pola = k::pesan_bulat_tak_tepat("\u{E003}", "\u{E004}", tipe);
        let (pre, sisa) = pola.split_once('\u{E003}').unwrap_or((&pola, ""));
        let (tengah, suf) = sisa.split_once('\u{E004}').unwrap_or((sisa, ""));
        let nol = Span { lo: crate::lexer::BytePos(0), hi: crate::lexer::BytePos(0), file_id: 0 };
        let isi = (|| {
            let mut x = self.intern_string(pre);
            for (i, bagian) in [Some(bulat), None, Some(hasil), None].into_iter().enumerate() {
                let y = match bagian {
                    Some(v) if v.ty == JrgType::F128 => self.teks_f128(v)?,
                    Some(v) => self.do_cast(v, &JrgType::Str, nol)?,
                    None => self.intern_string(if i == 1 { tengah } else { suf }),
                };
                x = self.str_concat(&x, &y)?;
            }
            Ok::<Val, String>(x)
        })();
        match isi {
            Ok(t) => {
                let (p, l) = self.split_str(&t);
                self.ensure_extern("declare void @jrg_panic(ptr, i64) cold nounwind noreturn", "jrg_panic");
                self.emit(format!("call void @jrg_panic(ptr {}, i64 {})", p, l));
                self.terminate("unreachable");
            }
            Err(_) => self.panik(&k::pesan_bulat_tak_tepat("?", "?", tipe)),
        }
    }

    fn bit_f128(&mut self, v: &Val) -> String {
        let i = self.fresh("f128i.");
        self.emit(format!("{} = bitcast fp128 {} to i128", i, v.text));
        i
    }

    /// `math::abs` tepat: bit tanda dinolkan.
    pub(crate) fn abs_f128(&mut self, v: &Val) -> Val {
        let (i, r) = (self.bit_f128(v), self.fresh("f128a."));
        let x = self.fresh("f128a.");
        self.emit(format!("{} = and i128 {}, {}", x, i, i128::MAX));
        self.emit(format!("{} = bitcast i128 {} to fp128", r, x));
        Val { text: r, ty: JrgType::F128 }
    }

    /// `math::is_nan` (`nan` = benar) dan `math::is_inf` dari pola bit: eksponen penuh, mantisa bukan/nol.
    pub(crate) fn kelas_f128(&mut self, v: &Val, nan: bool) -> Val {
        let i = self.bit_f128(v);
        let (m, h) = (self.fresh("f128k."), self.fresh("f128k."));
        self.emit(format!("{} = and i128 {}, {}", m, i, i128::MAX));
        let inf = 0x7fffu128 << 112;
        self.emit(format!("{} = icmp {} i128 {}, {}", h, if nan { "ugt" } else { "eq" }, m, inf));
        self.from_i1(&h)
    }

    /// `math::min`/`max` atas dua `f128`, rumus acuan `a < b $ a : b` (NaN ikut apa adanya). Campur jenis ditolak:
    /// acuan menjawab argumen ASLINYA, dan `f128` belum punya bentuk bertag.
    pub(crate) fn minmax_f128(&mut self, a: &Val, b: &Val, min: bool, nama: &str, span: Span) -> Result<Val, String> {
        if a.ty != b.ty {
            let apa = format!("{}` atas `{}` dan `{}", nama, a.ty.nama_typeof(), b.ty.nama_typeof());
            return Err(super::galat::tandai(span, k::pesan_f128_belum(&apa)));
        }
        let c = self.banding_f128(a, b);
        let (p, r) = (self.fresh("f128m."), self.fresh("f128m."));
        self.emit(format!("{} = icmp eq i32 {}, {}", p, c, if min { -1 } else { 1 }));
        self.emit(format!("{} = select i1 {}, fp128 {}, fp128 {}", r, p, a.text, b.text));
        Ok(Val { text: r, ty: JrgType::F128 })
    }

    /// `math::` satu argumen atas `f128`: yang tepat (sqrt, pembulatan) lewat C; transendental ditolak keras.
    pub(crate) fn math1_f128(&mut self, fname: &str, v: &Val, span: Span) -> Result<Val, String> {
        if !matches!(fname, "sqrt" | "floor" | "ceil" | "round" | "trunc") {
            let jrg = if fname == "log" { "ln" } else { fname };
            return Err(super::galat::tandai(span, k::pesan_f128_belum(&format!("math::{}", jrg))));
        }
        let f = format!("jrg_f128_{}_p", fname);
        let p = self.tempat_f128(v);
        let keluar = self.alloca_raw("f128.", "fp128", Some(16));
        self.ensure_extern(&format!("declare void @{}(ptr, ptr)", f), &f);
        self.emit(format!("call void @{}(ptr {}, ptr {})", f, keluar, p));
        Ok(self.muat_f128(&keluar))
    }
}

impl Codegen {
    /// `i1`: dua kotak bilangan (bulat, pecahan, `i128` buram, `f128`) dengan paling sedikit satu `f128` — jalurnya
    /// dinaikkan ke `f128` dengan aturan telanjang (keputusan Agus 2026-12-12). `None` selama `f128` mati (IR tetap).
    pub(crate) fn pakai_f128_bertag(&mut self, l: &Val, r: &Val, lt: &Val, rt: &Val) -> Option<String> {
        if !k::f128_diterima() { return None; }
        let mut bagian = Vec::new();
        for (v, t) in [(l, lt), (r, rt)] {
            let n = self.kotak_bilangan(v, t);
            let (q, b) = (self.fresh("anyq."), self.fresh("anyq."));
            self.emit(format!("{} = icmp eq i32 {}, {}", q, t.text, TAG_F128));
            self.emit(format!("{} = or i1 {}, {}", b, n, q));
            bagian.push((q, b));
        }
        let (a, b, h) = (self.fresh("anyq."), self.fresh("anyq."), self.fresh("anyq."));
        self.emit(format!("{} = and i1 {}, {}", a, bagian[0].1, bagian[1].1));
        self.emit(format!("{} = or i1 {}, {}", b, bagian[0].0, bagian[1].0));
        self.emit(format!("{} = and i1 {}, {}", h, a, b));
        Some(h)
    }

    /// Isi kotak bilangan sebagai `f128` (prasyarat `pakai_f128_bertag`): pecahan melebar tepat, bulat 64 bit tepat,
    /// `i128` buram harus tepat (kalimat `pesan_bulat_tak_tepat`).
    pub(crate) fn any_ke_f128(&mut self, v: &Val, tag: &Val, span: Span) -> Result<Val, String> {
        let slot = self.alloca_raw("anyf128.", "fp128", Some(16));
        let l = |cg: &mut Codegen, s: &str| cg.fresh_label(s);
        let (l14, lflt, lint, llbr, gab) =
            (l(self, "akf.f128."), l(self, "akf.flt."), l(self, "akf.int."), l(self, "akf.lbr."), l(self, "akf.gab."));
        self.terminate(format!("switch i32 {}, label %{} [ i32 {}, label %{} i32 {}, label %{} i32 {}, label %{} \
             i32 {}, label %{} ]", tag.text, llbr, TAG_F128, l14, TAG_FLOAT, lflt, TAG_F32, lflt, TAG_INT, lint));
        for (blok, ty) in [(l14, JrgType::F128), (lflt, JrgType::pecahan_bawaan()), (lint, JrgType::int_bawaan()), (llbr, JrgType::I128)] {
            self.start_block(blok);
            let x = self.buka_any(v, &ty, span)?;
            let f = if ty == JrgType::I128 { self.bulat_ke_f128_tepat(&x) } else { self.ke_f128(&x).expect("bilangan") };
            self.emit(format!("store fp128 {}, ptr {}, align 16", f.text, slot));
            self.terminate(format!("br label %{}", gab));
        }
        self.start_block(gab);
        Ok(self.muat_f128(&slot))
    }

    /// `op` atas dua kotak yang dinaikkan ke `f128` (`pakai_f128_bertag`): `+ - * /` dan bandingan seperti telanjang,
    /// `%`/`**` gagal keras saat jalan dengan kalimat yang sama. `None` = blok sudah ditutup oleh kegagalan.
    pub(crate) fn biner_any_f128(&mut self, op: &BinaryOp, l: &Val, r: &Val, lt: &Val, rt: &Val, span: Span)
        -> Result<Option<Val>, String>
    {
        let (a, b) = (self.any_ke_f128(l, lt, span)?, self.any_ke_f128(r, rt, span)?);
        match op {
            BinaryOp::Rem | BinaryOp::Pow => {
                self.panik(&k::pesan_f128_belum(if *op == BinaryOp::Rem { "%" } else { "**" }));
                Ok(None)
            }
            _ => self.biner_f128(op, &a, &b, span).map(Some),
        }
    }
}
