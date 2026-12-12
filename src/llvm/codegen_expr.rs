// src/llvm/codegen_expr.rs — jrgc LLVM backend — src/llvm/codegen_expr.rs
// Expression-level lowering. Continuation of `Codegen` from codegen.rs.

#![allow(dead_code)]

use crate::parser::*;
use crate::lexer::Span;

use super::codegen::{Codegen, Val};
use super::sema::*;
use super::types::*;

pub fn fmt_hexfloat(v: f64) -> String {
    format!("0x{:016X}", v.to_bits())
}

/// Konstanta pecahan di IR teks menurut lebar tempatnya: `double` = bit `f64`; `float` = bit `f64` dari nilai yang SUDAH
/// `f32` (llvm-as menolak yang tidak tepat), dibulatkan sekali dari teks literal kalau ada. `fp128` menyusul (P4).
pub fn konstanta_pecahan(v: f64, teks: Option<&str>, ty: &JrgType) -> String {
    match ty {
        JrgType::F32 => {
            let f = teks.and_then(crate::interpreter::konversi::pecahan32_dari_teks).unwrap_or(v as f32);
            fmt_hexfloat(f as f64)
        }
        _ => fmt_hexfloat(v),
    }
}

/// Tipe yang dipakai sebuah literal kalau TIDAK ada konteks yang memberinya.
fn tipe_literal_tanpa_konteks(lit: &LitKind) -> Option<JrgType> {
    match lit {
        LitKind::Int(_, l) => Some(JrgType::dari_label(*l)),
        LitKind::Float(_, _) => Some(JrgType::pecahan_bawaan()),
        _ => None,
    }
}

/// Tipe bawaan sebuah EKSPRESI literal (termasuk yang dibungkus `-`).
pub(crate) fn tipe_bawaan_ekspresi(e: &Expr) -> Option<JrgType> {
    match e {
        Expr::Literal(lit, _) => tipe_literal_tanpa_konteks(lit),
        Expr::Unary { op: UnaryOp::Neg, expr, .. } => tipe_bawaan_ekspresi(expr),
        _ => None,
    }
}

fn is_malleable_literal(e: &Expr) -> bool {
    match e {
        Expr::Literal(LitKind::Int(_, _), _) | Expr::Literal(LitKind::Float(_, _), _) => true,
        Expr::Unary { op: UnaryOp::Neg, expr, .. } => is_malleable_literal(expr),
        // `[]` termasuk di sini karena sifatnya PERSIS sama dengan literal angka:
        // tipenya belum ditentukan sampai konteks memberinya.
        Expr::Array { elems, .. } if elems.is_empty() => true,
        _ => false,
    }
}

/// Operator aritmetika/bit atas literal bulat saja, dengan setidaknya satu literal di luar `i64`.
fn pohon_literal_lebar(e: &Expr) -> bool {
    fn pohon(e: &Expr, lebar: &mut bool) -> bool {
        match e {
            Expr::Literal(LitKind::Int(n, _), _) => { if *n > i64::MAX as u128 { *lebar = true; } true }
            Expr::Unary { op: UnaryOp::Neg, expr, .. } => pohon(expr, lebar),
            Expr::Binary { op, lhs, rhs, .. } => matches!(op, BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul
                | BinaryOp::Div | BinaryOp::Rem | BinaryOp::BitAnd | BinaryOp::BitOr | BinaryOp::BitXor)
                && pohon(lhs, lebar) && pohon(rhs, lebar),
            _ => false,
        }
    }
    let mut lebar = false;
    pohon(e, &mut lebar) && lebar
}

/// Aturan L ekspresi konstan — satu definisi dengan acuan (`crate::f128`).
pub(crate) use crate::f128::pohon_pecahan_konstan;

/// Lebar yang memakai aturan L ekspresi konstan di LLVM. `f32` menyusul bersama sisi acuan (P4.4), supaya tiga
/// mesin berganti arti bersamaan.
fn lebar_aturan_l(t: &JrgType) -> bool { *t == JrgType::F128 }

/// Eksponen bulat negatif yang DITULIS (`2 ** -1`): hasilnya pecahan, seperti di dua mesin
/// lain, dan tipenya bisa diputuskan saat kompilasi karena tandanya terlihat di sumber.
pub(crate) fn eksponen_negatif_tertulis(e: &Expr) -> Option<f64> {
    match e {
        Expr::Unary { op: UnaryOp::Neg, expr, .. } => match expr.as_ref() {
            Expr::Literal(LitKind::Int(n, _), _) if *n > 0 => Some(-(*n as f64)),
            _ => None,
        },
        _ => None,
    }
}

/// Ubah literal pola menjadi ekspresi (`-5` di pola disimpan parser sebagai `Int((-5) as u128)`).
fn expr_dari_lit_pola(lit: &LitKind, span: Span) -> Expr {
    match lit {
        LitKind::Int(n, _) if (*n as i128) < 0 => {
            let pos = (*n as i128).wrapping_neg() as u128;
            Expr::Unary {
                op: UnaryOp::Neg,
                expr: Box::new(Expr::Literal(LitKind::bulat(pos), span)),
                span,
            }
        }
        _ => Expr::Literal(lit.clone(), span),
    }
}

/// Ekspresi yang nilainya adalah nilai salah satu anaknya, atau konstruktor `Ok`/`Err` itu sendiri.
fn meneruskan_kembali(e: &Expr) -> bool {
    match e {
        Expr::If(_) | Expr::Match { .. } | Expr::Ternary { .. } | Expr::Block(_) => true,
        Expr::Call { func, .. } => match &**func {
            Expr::Ident(n, _) => matches!(n.as_str(), "Ok" | "Err"),
            Expr::PathExpr { segments, .. } =>
                segments.len() == 2 && segments[0] == "Result" && matches!(segments[1].as_str(), "Ok" | "Err"),
            _ => false,
        },
        _ => false,
    }
}

impl Codegen {
    /// Pembungkus: jalankan lowering-nya, lalu kalau gagal TANPA lokasi, tandai
    /// dengan span ekspresi ini.
    pub fn codegen_expr(&mut self, expr: &Expr, expected: Option<&JrgType>) -> Result<Val, String> {
        // Span aktif juga DIPASANG di sini, bukan cuma dipakai saat gagal:
        // jalur yang mengumpulkan error (`coerce` → `lapor`) tidak lewat
        // `map_err`, jadi ia butuh span yang sedang berlaku.
        let lama = self.masuk_span(expr.span());
        // Posisi kembali cuma diteruskan ke cabang (`if`/`match`/ternary/blok) dan konstruktor `Ok`/`Err`.
        let kembali = self.di_kembali;
        if kembali && !meneruskan_kembali(expr) { self.di_kembali = false; }
        // Panggilan di posisi kembali tidak dicatat di `jrg_rekursi`: tulisan sesudahnya menghalangi eliminasi tail call.
        let ekor = if kembali && matches!(expr, Expr::Call { .. }) { Some(self.span_ekor.replace(expr.span())) } else { None };
        let hasil = self.codegen_expr_dalam(expr, expected)
            .map_err(|e| crate::llvm::galat::beri_span_bila_kosong(e, expr.span()));
        if let Some(l) = ekor { self.span_ekor = l; }
        self.di_kembali = kembali;
        self.pulih_span(lama);
        hasil
    }

    fn codegen_expr_dalam(&mut self, expr: &Expr, expected: Option<&JrgType>) -> Result<Val, String> {
        match expr {
            Expr::Literal(lit, span) => self.codegen_literal(lit, expected, *span),
            Expr::Ident(name, span) => self.codegen_ident(name, expected, *span),
            Expr::Unary { op, expr, span } => self.codegen_unary(op, expr, expected, *span),
            Expr::Binary { op, lhs, rhs, span, .. } if expected.is_some_and(|t| t.is_int() && *t != JrgType::int_bawaan()) && pohon_literal_lebar(expr) => {
                // Pohon literal bulat yang memuat literal di luar 64 bit (`f(18446744073709551616 / 2)` ke `i128`):
                // dihitung di tipe petunjuknya — dulu literalnya ditolak sebagai `int` walau tempatnya lebih lebar.
                let lv = self.codegen_expr(lhs, expected)?;
                let rv = self.codegen_expr(rhs, expected)?;
                self.gabung_biner_nilai(op, lv, Some(lhs), rv, Some(rhs), true, *span)
            }
            Expr::Binary { op, lhs, rhs, span, .. }
                if expected.is_some_and(lebar_aturan_l) && pohon_pecahan_konstan(expr) == Some(true) => {
                // Dihitung di lebar tempatnya dari teks tiap literal; sub-pohon yang cuma bulat tetap aritmetika bulat.
                let w = |e: &Expr| if pohon_pecahan_konstan(e) == Some(true) { expected } else { None };
                let lv = self.codegen_expr(lhs, w(lhs))?;
                let rv = self.codegen_expr(rhs, w(rhs))?;
                self.gabung_biner_nilai(op, lv, Some(lhs), rv, Some(rhs), true, *span)
            }
            Expr::Binary { op, lhs, rhs, span, .. } => self.codegen_binary(op, lhs, rhs, *span),
            Expr::Ternary { cond, then, else_, span } => self.codegen_ternary(cond, then, else_, expected, *span),
            Expr::Pipe { lhs, rhs, span } => self.codegen_pipe(lhs, rhs, expected, *span),
            Expr::Cast { expr, ty, span } => self.codegen_cast(expr, ty, *span),
            Expr::Field { obj, field, span } => self.codegen_field(obj, field, *span),
            Expr::Method { obj, method, args, span } => self.codegen_method(obj, method, args, expected, *span),
            Expr::Index { obj, idx, span } => self.codegen_index(obj, idx, *span),
            Expr::Slice { obj, lo, hi, span } => self.codegen_slice(obj, lo, hi, *span),
            Expr::Call { func, args, span } => self.codegen_call(func, args, expected, *span),
            Expr::Await { .. } => Err("`await` belum didukung backend LLVM v1 (async/concurrency belum diimplementasi)".into()),
            Expr::Propagate { expr, span, .. } => self.codegen_propagate(expr, *span),
            Expr::Closure { params, body, is_move, span, ret } => {
                // Anotasi kembalian pecahan adalah titik N4 (rencana pecahan); dititipkan ke `closure_dgn`.
                self.ret_closure_tertulis = ret.as_ref().and_then(|t| self.resolve_type_pub(t).ok());
                self.codegen_closure(params, body, *is_move, expected, *span)
            }
            Expr::Block(b) => self.codegen_block_expr(b, expected),
            Expr::Struct { ty, fields, spread, span } => self.codegen_struct_lit(ty, fields, spread, expected, *span),
            Expr::Array { elems, span } => self.codegen_array_lit(elems, expected, *span),
            Expr::ArrayRepeat { elem, count, span } => self.codegen_array_repeat(elem, count, expected, *span),
            Expr::Tuple { elems, .. } if elems.is_empty() => Ok(Val::unit()),
            Expr::Tuple { elems, span } => self.codegen_tuple_lit(elems, expected, *span),
            Expr::Range { .. } => Err("nilai `Range` berdiri sendiri belum didukung (pakai langsung sebagai target `for x in lo..hi`)".into()),
            Expr::MakeChan { ty, cap, span } => self.codegen_make_chan(ty, cap, *span),
            Expr::Send { chan, val, span } => self.codegen_send(chan, val, *span),
            Expr::Recv { chan, span } => self.codegen_recv(chan, *span),
            Expr::PathExpr { segments, span } => self.codegen_path_expr(segments, expected, *span),
            Expr::Match { scrutinee, arms, span } => self.codegen_match_expr(scrutinee, arms, expected, *span),
            Expr::If(s) => self.codegen_if_expr(s, expected),
            // Sama seperti di VM: ditolak terang-terangan, bukan diam-diam
            // menghasilkan string kosong. Interpreter adalah acuan semantik.
            Expr::Template { parts, span } => self.codegen_template(parts, *span),
            Expr::Error(_) => Err("ekspresi tidak valid (parse error)".into()),
        }
    }

    pub fn codegen_block_expr(&mut self, block: &Block, expected: Option<&JrgType>) -> Result<Val, String> {
        self.push_scope();
        // Fungsi bernama di blok diangkat seperti di badan fungsi (`codegen_stmt_block`).
        self.hoist_fn_bersarang(block);
        let r = (|cg: &mut Self| {
            for (i, stmt) in block.stmts.iter().enumerate() {
                cg.tandai_pop_pindah(&block.stmts, i, block.tail.as_deref());
                cg.codegen_stmt(stmt)?;
                if cg.is_terminated() { break; }
            }
            Ok(if cg.is_terminated() {
                Val { text: "undef".into(), ty: expected.cloned().unwrap_or(JrgType::Unit) }
            } else if let Some(tail) = &block.tail {
                cg.codegen_expr(tail, expected)?
            } else {
                Val::unit()
            })
        })(self);
        self.fn_bersarang.pop();
        self.pop_scope();
        r
    }

    // ── literals / idents ───────────────────────────────────────────────

    fn codegen_literal(&mut self, lit: &LitKind, expected: Option<&JrgType>, _span: Span) -> Result<Val, String> {
        match lit {
            // Tempat `f128`: diturunkan selebar `i128` lalu masuk aturan bulat-tepat `f128` (`koersi_f128`).
            LitKind::Int(v, _) if expected == Some(&JrgType::F128) && *v <= i128::MAX as u128 =>
                Ok(Val { text: v.to_string(), ty: JrgType::I128 }),
            LitKind::Int(v, _) => {
                // Literal bulat tetap bulat di tempat bertipe pecahan, seperti di dua mesin lain;
                // tempat yang menyimpannya menolak (`pesan_ganti_jenis`), aritmetika mempromosikannya.
                let ty = match expected {
                    Some(t) if t.is_numeric() && !t.is_float() => t.clone(),
                    _ => tipe_literal_tanpa_konteks(lit).expect("Int selalu punya bawaan"),
                };
                if ty.is_float() {
                    Ok(Val { text: fmt_hexfloat(*v as f64), ty })
                } else {
                    // Dulu dipotong diam-diam: `170141183460469231731687303715884105727` jadi `-1`.
                    let (lo, hi) = super::codegen_konversi::jangkauan(&ty);
                    if *v > hi as u128 {
                        return Err(super::galat::tandai(_span, pesan_literal_tak_muat(*v, &ty, lo, hi)));
                    }
                    Ok(Val { text: v.to_string(), ty })
                }
            }
            LitKind::Float(v, label) if expected == Some(&JrgType::F128) =>
                Ok(Val { text: super::codegen_f128::literal_f128(*v, label.teks.as_deref()), ty: JrgType::F128 }),
            LitKind::Float(v, label) => {
                let ty = match expected {
                    Some(t) if t.is_float() => t.clone(),
                    _ => tipe_literal_tanpa_konteks(lit).expect("Float selalu punya bawaan"),
                };
                Ok(Val { text: konstanta_pecahan(*v, label.teks.as_deref(), &ty), ty })
            }
            LitKind::Imag(_) => Err("bilangan imajiner/kompleks belum didukung backend LLVM v1".into()),
            LitKind::Rune(c) => Ok(Val { text: (*c as u32).to_string(), ty: JrgType::Rune }),
            LitKind::Str(s) | LitKind::RawStr(s) => Ok(self.intern_string(s)),
            LitKind::Bool(b) => Ok(Val { text: (if *b { "1" } else { "0" }).to_string(), ty: JrgType::Bool }),
            LitKind::Nil => Ok(Val { text: "zeroinitializer".into(), ty: JrgType::Nil }),
        }
    }

    fn codegen_ident(&mut self, name: &str, expected: Option<&JrgType>, span: Span) -> Result<Val, String> {
        if let Some((ptr, ty)) = self.lookup_local(name) {
            self.periksa_isi(&ptr);
            return Ok(self.load_place(&ptr, &ty));
        }
        // `var` tingkat modul dicari SESUDAH lokal: sebuah lokal bernama sama
        // menutupinya, sama seperti di acuannya.
        if let Some((sym, ty)) = self.var_global.get(&self.k(name)).cloned() {
            return Ok(self.load_place(&sym, &ty));
        }
        // Varian enum TANPA payload, disebut telanjang (`B`, bukan `E::B`).
        if let Some(r) = self.varian_unit_telanjang(name, span) { return r; }
        // Nama fungsi yang dipakai sebagai nilai. Sesudah lokal dan global,
        // supaya sebuah variabel bernama sama tetap menang.
        if let Some(r) = self.nilai_fungsi_bernama(name, expected, span) { return r; }
        if name == "None" {
            let t = match expected {
                Some(JrgType::Enum(en)) if self.option_args.contains_key(en) => self.option_args[en].clone(),
                _ if self.mode_duga => return Ok(Self::nilai_belum_tahu()),
                _ => JrgType::Any,
            };
            let en = self.instantiate_option(&t);
            return self.build_enum_unit_variant(&en, "None");
        }
        if let Some(c) = self.tables.consts.get(&self.k(name)).cloned() {
            let want = match &c.ty {
                Some(te) => Some(self.resolve_type_pub(te)?),
                None => expected.cloned(),
            };
            return self.codegen_expr(&c.value, want.as_ref());
        }
        // Kata dari bahasa lain dijawab padanannya lewat definisi BERSAMA, bukan
        // tebakan ejaan — Fase MUDAH-2 menutup ini untuk dua mesin, dan backend ini …
        if crate::interpreter::padanan_bahasa_lain(name).is_some() {
            return Err(crate::interpreter::pesan_nama_tak_dikenal(name, None));
        }
        if let Some(r) = self.nilai_konstruktor(name, expected, span) { return r; }
        if let Some(p) = self.penjelasan_bukan_nilai(name) { return Err(p); }
        // Bawaan bahasa yang disebut tanpa dipanggil: closure `<native fn>` kalau aritasnya tetap.
        if let Some(r) = self.nilai_bawaan(name, expected, span) { return r; }
        if crate::vm::ada_builtin(name) {
            return Err(format!(
                "`{0}` dipakai sebagai NILAI (tanpa dipanggil), dan backend `--emit-llvm` belum mendukung \
                 fungsi bawaan sebagai nilai\nbantuan: bungkus dengan closure — `|x| {0}(x)` — atau jalankan tanpa `--emit-llvm`", name));
        }
        Err(format!("`{}` tidak ditemukan (variabel/konstanta tidak dikenal)", name))
    }

    // ── unary / binary ──────────────────────────────────────────────────

    fn codegen_unary(&mut self, op: &UnaryOp, e: &Expr, expected: Option<&JrgType>, span: Span) -> Result<Val, String> {
        match op {
            UnaryOp::Neg => {
                // Petunjuk tak bertanda tidak dipakai: `a > -1` atas `uint` dulu menurunkan `-1` sebagai `u64` lalu
                // gagal "tidak muat"; acuan menjawab `false`/`true`. Sebagai `int`, pembandingan campurnya tepat.
                let hint = expected.filter(|t| !(t.is_int() && !t.is_signed_int())).cloned();
                // `-9223372036854775808`: literalnya sendiri satu di atas batas, negasinya muat.
                if let Expr::Literal(LitKind::Int(n, l), _) = e {
                    let ty = match &hint { Some(t) if t.is_int() => t.clone(), _ => JrgType::dari_label(*l) };
                    let (lo, hi) = super::codegen_konversi::jangkauan(&ty);
                    if lo < 0 && *n == hi as u128 + 1 && !hint.as_ref().is_some_and(|t| t.is_float()) {
                        return Ok(Val { text: lo.to_string(), ty });
                    }
                }
                let v = self.codegen_expr(e, hint.as_ref())?;
                if let Some(h) = self.operator_pengguna_unary(op, &v, span)? {
                    return Ok(h);
                }
                if let JrgType::Vektor(n) = v.ty { return Ok(self.negasi_vektor(&v, n)); }
                if v.ty == JrgType::F128 { return Ok(self.negasi_f128(&v)); }
                if v.ty.is_float() {
                    let r = self.fresh("neg.");
                    self.emit(format!(
                        "{} = fneg{} {} {}",
                        r,
                        self.fast_math_flag(),
                        v.ty.llvm_ty(),
                        v.text
                    ));
                    Ok(Val { text: r, ty: v.ty })
                } else if v.ty.is_int() {
                    Ok(self.negasi_terperiksa(&v, 4))
                } else {
                    Err(format!("operator unary `-` tidak berlaku untuk tipe `{}`", v.ty))
                }
            }
            UnaryOp::Not => {
                let v = self.codegen_expr(e, Some(&JrgType::Bool))?;
                // `not`/`bit_not` milik pemakai, seperti `neg` di atas — dulu cuma `-` yang dilayani.
                if let Some(h) = self.operator_pengguna_unary(op, &v, span)? { return Ok(h); }
                if v.ty.is_int() || v.ty.is_float() || matches!(v.ty, JrgType::Str | JrgType::Rune | JrgType::Nil) {
                    if v.ty.is_int() {
                        return Err("operator `!` cuma untuk bool, dapat `int` — kalau maksudnya \
                            membalik bit, pakai `~`; kalau maksudnya \"nilainya nol atau \
                            bukan\", tulis perbandingannya eksplisit (mis. `x == 0`)".to_string());
                    }
                    return Err(crate::interpreter::pesan_op_unary("!", &v.ty.nama_typeof()));
                }
                // Nilai bertag dibuka ketat: acuan menolak `!` atas yang bukan bool, jadi truthiness tidak berlaku di sini.
                let v = if v.ty == JrgType::Any { self.coerce(&v, &JrgType::Bool) } else { self.coerce_longgar(&v, &JrgType::Bool) };
                let i1 = self.to_i1(&v);
                let r = self.fresh("not.");
                self.emit(format!("{} = xor i1 {}, true", r, i1));
                Ok(self.from_i1(&r))
            }
            UnaryOp::BitNot => {
                let hint = expected.cloned();
                let v = self.codegen_expr(e, hint.as_ref())?;
                if let Some(h) = self.operator_pengguna_unary(op, &v, span)? { return Ok(h); }
                if !v.ty.is_int() { return Err(format!("operator `~` butuh tipe integer, dapat `{}`", v.ty)); }
                // Acuan: `~x` atas tak bertanda adalah `-(x) - 1` bertipe `int` (AGI-20261202-13), bukan komplemen
                // di lebarnya sendiri. Di atas 2^63 hasilnya di luar 64 bit: gagal keras, seperti luapan lain.
                if !v.ty.is_signed_int() && v.ty.int_bits().is_some_and(|b| b <= 64) {
                    let x = if v.ty.int_bits() == Some(64) {
                        let besar = self.fresh("bnot.");
                        self.emit(format!("{} = icmp slt i64 {}, 0", besar, v.text));
                        self.gagal_bila(&besar, |cg| cg.panik("hasil `~` atas bilangan tak bertanda sebesar ini di luar \
                            64 bit backend `--emit-llvm` (dua mesin lain menghitung di 128 bit)"));
                        v.text.clone()
                    } else {
                        let z = self.fresh("bnot.");
                        self.emit(format!("{} = zext {} {} to i64", z, v.ty.llvm_ty(), v.text));
                        z
                    };
                    let r = self.fresh("bnot.");
                    self.emit(format!("{} = xor i64 {}, -1", r, x));
                    return Ok(Val { text: r, ty: JrgType::I64 });
                }
                let r = self.fresh("bnot.");
                self.emit(format!("{} = xor {} {}, -1", r, v.ty.llvm_ty(), v.text));
                Ok(Val { text: r, ty: v.ty })
            }
            UnaryOp::Ref | UnaryOp::RefMut | UnaryOp::Move => self.codegen_expr(e, expected),
            UnaryOp::Deref => Err("dereference mentah (`*ptr`) belum didukung backend LLVM v1".into()),
        }
    }

    /// Petunjuk tipe untuk sisi KEDUA, dari tipe nyata sisi pertama.
    pub(crate) fn petunjuk_biner(ty: &JrgType) -> Option<JrgType> {
        // `nil` dan `()` tidak pernah memaksa tipe sisi lain (`kosong() == 6`).
        if matches!(ty, JrgType::Nil | JrgType::Unit) {
            return None;
        }
        // String, pegangan (`Atomic`, `Mutex`, channel) dan fungsi tidak memaksa tipe sisi lain: `f == 1` adalah
        // `false` seperti acuan, bukan literal `1` yang dipaksa jadi fungsi lalu ditolak.
        if *ty == JrgType::Str || matches!(ty, JrgType::Sinkron(_) | JrgType::Chan(_) | JrgType::Fn(..) | JrgType::Alamat | JrgType::Vektor(_)) {
            None
        } else {
            Some(ty.clone())
        }
    }

    fn koersi_dengan_lawan(&mut self, op: &BinaryOp, e: &Expr, v: Val, lawan: &JrgType, punya_hint: bool) -> Val {
        let skalar = |t: &JrgType| !matches!(t, JrgType::Array(_, _) | JrgType::Slice(_)
                                           | JrgType::Tuple(_) | JrgType::Struct(_) | JrgType::Fn(..));
        // Literal pecahan tidak dipotong ke int; literal angka di `==` tidak ikut rune/bool.
        // Literal bulat di perbandingan dengan pecahan tetap bulat: dibandingkan tepat (AGI-20261202-03).
        let banding = matches!(op, BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge);
        let boleh_ikut = |dari: &JrgType, ke: &JrgType| !(dari.is_float() && ke.is_int())
            && !(banding && dari.is_int() && ke.is_float());
        let angka_ke_non = matches!(op, BinaryOp::Eq | BinaryOp::Ne)
            && tipe_bawaan_ekspresi(e).is_some()
            && matches!(lawan, JrgType::Bool | JrgType::Rune);
        // Literal negatif tidak ikut lawan tak bertanda (`a > -1` atas `uint`): koersi longgar membaca `-1` sebagai
        // 18446744073709551615; sebagai `int` ia dibanding di lebar bersama dan jawabannya tepat.
        let negatif_ke_tak_bertanda = matches!(e, Expr::Unary { op: UnaryOp::Neg, .. })
            && lawan.is_int() && !lawan.is_signed_int();
        // Literal pecahan lawan kotak: dikotak nanti menurut tag lawannya saat jalan (`literal_lawan_kotak`, aturan L).
        if crate::interpreter::konversi::f32_sungguhan() && *lawan == JrgType::Any && v.ty.is_float() { return v; }
        if is_malleable_literal(e) && punya_hint && !angka_ke_non && !negatif_ke_tak_bertanda
            && skalar(&v.ty) && skalar(lawan) && boleh_ikut(&v.ty, lawan)
        {
            self.coerce_longgar(&v, lawan)
        } else {
            v
        }
    }

    /// Pembanding atas literal larik yang elemen literalnya jelas berjenis lain dari petunjuknya (`[2] > [1.5]`):
    /// petunjuknya tidak dipakai, jadi kedua larik dibandingkan per elemen seperti acuan.
    fn literal_larik_lain(op: &BinaryOp, e: &Expr, petunjuk: &JrgType) -> bool {
        if !matches!(op, BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge) { return false; }
        fn beda(e: &Expr, t: &JrgType) -> bool {
            match (e, t) {
                (Expr::Array { elems, .. }, JrgType::Array(el, _) | JrgType::Slice(el)) => elems.iter().any(|x| beda(x, el)),
                (Expr::Literal(lit, _), t) => {
                    let j = match lit { LitKind::Int(_, _) => 0, LitKind::Float(_, _) => 1, LitKind::Str(_) | LitKind::RawStr(_) => 2,
                                        LitKind::Bool(_) => 3, _ => return false };
                    let k = if t.is_int() { 0 } else { match t { JrgType::F64 => 1, JrgType::Str => 2, JrgType::Bool => 3, _ => return false } };
                    j != k
                }
                _ => false,
            }
        }
        matches!(e, Expr::Array { .. }) && beda(e, petunjuk)
    }

    /// `[a] == [n]` dengan `a: uint`, `n: int`: petunjuk `[]uint` dari kiri dulu memaksa `n` ke `u64` (`-1` gagal "tidak
    /// muat"); tanpa petunjuk kedua larik dibandingkan per elemen lewat jalur kotak, seperti acuan.
    fn elemen_bertanda_ke_tak_bertanda(&self, op: &BinaryOp, e: &Expr, petunjuk: &JrgType) -> bool {
        let banding = matches!(op, BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge);
        let (Expr::Array { elems, .. }, JrgType::Array(el, _) | JrgType::Slice(el)) = (e, petunjuk) else { return false };
        banding && el.is_int() && !el.is_signed_int() && elems.iter().any(|x| !matches!(x, Expr::Literal(..))
            && self.peek_expr_type(x).is_some_and(|t| t.is_int() && t.is_signed_int()))
    }

    fn codegen_binary(&mut self, op: &BinaryOp, lhs: &Expr, rhs: &Expr, span: Span) -> Result<Val, String> {
        if matches!(op, BinaryOp::And | BinaryOp::Or) {
            return self.codegen_short_circuit(op, lhs, rhs, span);
        }
        // Rantai teks `a + b + c + ..`: satu alokasi untuk semuanya.
        if *op == BinaryOp::Add {
            if let Some(r) = self.coba_sambung_teks(lhs, rhs, span) { return r; }
        }
        // ── operand diturunkan SEKALI, keputusannya dari tipe NYATA ───────
        let lhs_malleable = is_malleable_literal(lhs);
        let rhs_malleable = is_malleable_literal(rhs);

        let (lv, rv) = if lhs_malleable && !rhs_malleable {
            let rv = self.codegen_expr(rhs, None)?;
            let h = Self::petunjuk_biner(&rv.ty);
            let h = h.filter(|t| !Self::literal_larik_lain(op, lhs, t)).and_then(|t| isi_tanpa_lebar_pecahan(&t, lhs));
            let lv = self.codegen_expr(lhs, h.as_ref())?;
            let lv = self.koersi_dengan_lawan(op, lhs, lv, &rv.ty, h.is_some());
            (lv, rv)
        } else {
            let lv = self.codegen_expr(lhs, None)?;
            // Operan kiri milik `var` modul disalin dulu bila operan kanan bisa menulisnya.
            let lv = if (Self::punya_penunjuk(&lv.ty) || self.isi_dalam_perlu_salin(&lv.ty))
                && self.akar_var_modul(lhs) && self.bisa_menulis_modul(rhs) { self.salin_dalam(&lv) } else { lv };
            let h = Self::petunjuk_biner(&lv.ty);
            let h = h.filter(|t| !Self::literal_larik_lain(op, rhs, t) && !self.elemen_bertanda_ke_tak_bertanda(op, rhs, t))
                .and_then(|t| isi_tanpa_lebar_pecahan(&t, rhs));
            let rv = self.codegen_expr(rhs, h.as_ref())?;
            let rv = if rhs_malleable {
                self.koersi_dengan_lawan(op, rhs, rv, &lv.ty, h.is_some())
            } else { rv };
            (lv, rv)
        };
        self.gabung_biner_nilai(op, lv, Some(lhs), rv, Some(rhs), true, span)
    }

    /// Satukan dua nilai ter-lower memakai aturan operator biner LLVM (juga dipakai pola literal).
    fn gabung_biner_nilai(
        &mut self,
        op: &BinaryOp,
        lv: Val,
        lhs: Option<&Expr>,
        rv: Val,
        rhs: Option<&Expr>,
        pakai_user_op: bool,
        span: Span,
    ) -> Result<Val, String> {
        // `==` lintas golongan skalar diputuskan sebelum penyatuan (`'o' == 111`, `true == -5`).
        if matches!(op, BinaryOp::Eq | BinaryOp::Ne) {
            let angka = |e: &Expr| tipe_bawaan_ekspresi(e).is_some();
            let bukan_angka = |t: &JrgType| matches!(t, JrgType::Rune | JrgType::Bool);
            if (lhs.is_some_and(angka) && bukan_angka(&rv.ty))
                || (rhs.is_some_and(angka) && bukan_angka(&lv.ty))
            {
                return Ok(Val { text: if *op == BinaryOp::Ne { "1" } else { "0" }.to_string(), ty: JrgType::Bool });
            }
        }
        // Aturan L atas nilai bertag: literal pecahan yang berpasangan dengan kotak dikotak sebagai `f32` (dibulatkan dari
        // teksnya) kalau kotak itu `f32` saat jalan, selain itu `float` — seperti acuan yang memutuskannya saat jalan.
        let (lv, rv) = if crate::interpreter::konversi::f32_sungguhan() {
            let lv = if rv.ty == JrgType::Any { self.literal_lawan_kotak(lhs, lv, &rv, span)? } else { lv };
            let rv = if lv.ty == JrgType::Any { self.literal_lawan_kotak(rhs, rv, &lv, span)? } else { rv };
            (lv, rv)
        } else { (lv, rv) };
        // Bulat lawan pecahan dibandingkan TEPAT, bukan lewat `sitofp` yang membulatkan di atas 2^53 (AGI-20261202-03).
        let bulat_64 = |t: &JrgType| t.is_int() && t.int_bits().is_some_and(|b| b < 64 || (b == 64 && t.is_signed_int()));
        let banding = matches!(op, BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge);
        if banding && ((bulat_64(&lv.ty) && rv.ty.is_float()) || (lv.ty.is_float() && bulat_64(&rv.ty))) {
            let kiri_bulat = lv.ty.is_int();
            let (iv, fv) = if kiri_bulat { (&lv, &rv) } else { (&rv, &lv) };
            let i = self.coerce_longgar(iv, &JrgType::lebar_mesin());
            let f = self.coerce_longgar(fv, &JrgType::F64);
            self.ensure_extern("declare i32 @jrg_banding_if(i64, double)", "jrg_banding_if");
            let r = self.fresh("bif.");
            self.emit(format!("{} = call i32 @jrg_banding_if(i64 {}, double {})", r, i.text, f.text));
            // `s` = urutan kiri lawan kanan; NaN (2) jadi ±2, jadi tidak pernah -1/0/1.
            let s = if kiri_bulat { r } else { let n = self.fresh("bif."); self.emit(format!("{} = sub i32 0, {}", n, r)); n };
            let h = self.fresh("bif.");
            match op {
                BinaryOp::Eq => self.emit(format!("{} = icmp eq i32 {}, 0", h, s)),
                BinaryOp::Ne => self.emit(format!("{} = icmp ne i32 {}, 0", h, s)),
                BinaryOp::Lt => self.emit(format!("{} = icmp eq i32 {}, -1", h, s)),
                BinaryOp::Gt => self.emit(format!("{} = icmp eq i32 {}, 1", h, s)),
                _ => {
                    // `<=`: -1 atau 0; `>=`: 0 atau 1.
                    let geser = self.fresh("bif.");
                    let tambah = if matches!(op, BinaryOp::Le) { 1 } else { 0 };
                    self.emit(format!("{} = add i32 {}, {}", geser, s, tambah));
                    self.emit(format!("{} = icmp ult i32 {}, 2", h, geser));
                }
            }
            return Ok(self.from_i1(&h));
        }

        let (lv, rv) = self.naikkan_campuran(lv, rv);
        if *op == BinaryOp::Pow && lv.ty.is_int() && rv.ty.is_int() {
            if let Some(k) = rhs.and_then(eksponen_negatif_tertulis) { return Ok(self.pangkat_pecahan(&lv, k)); }
        }
        if pakai_user_op {
            if let Some(h) = self.operator_pengguna_biner(op, &lv, &rv, span)? {
                return Ok(h);
            }
        }
        if let Some(v) = Self::banding_beda_golongan(op, &lv.ty, &rv.ty) { return Ok(v); }
        self.gabung_nilai(op, lv, rv, span)
    }

    /// Uji `lv == lit` dengan definisi `==` yang sama dengan operator `==` biner.
    /// `v` adalah literal pecahan (`e`) yang berpasangan dengan kotak `lawan`: kotak pilihan saat jalan — `f32` dari
    /// teksnya kalau `lawan` bertag `f32`, `float` selain itu. Bukan literal pecahan: `v` apa adanya.
    fn literal_lawan_kotak(&mut self, e: Option<&Expr>, v: Val, lawan: &Val, span: Span) -> Result<Val, String> {
        let (neg, inti) = match e {
            Some(Expr::Unary { op: UnaryOp::Neg, expr, .. }) => (true, &**expr),
            Some(x) => (false, x),
            None => return Ok(v),
        };
        let Expr::Literal(LitKind::Float(f, label), _) = inti else { return Ok(v) };
        if v.ty == JrgType::Any || !v.ty.is_float() { return Ok(v); }
        let teks = label.teks.as_deref().map(|t| if neg { format!("-{}", t) } else { t.to_string() });
        let f = if neg { -*f } else { *f };
        let k64 = self.kotak_any(&v, span)?;
        let c32 = Val { text: konstanta_pecahan(f, teks.as_deref(), &JrgType::F32), ty: JrgType::F32 };
        let k32 = self.kotak_any(&c32, span)?;
        let tag = self.tag_any(lawan);
        let (c, r) = (self.fresh("litk."), self.fresh("litk."));
        self.emit(format!("{} = icmp eq i32 {}, {}", c, tag.text, super::codegen_any::TAG_F32));
        self.emit(format!("{} = select i1 {}, %JrgAny {}, %JrgAny {}", r, c, k32.text, k64.text));
        if !crate::interpreter::konversi::f128_diterima() { return Ok(Val { text: r, ty: JrgType::Any }); }
        // `f128` lawan: literalnya dibaca 128 bit dari teksnya, seperti telanjang.
        let c128 = Val { text: super::codegen_f128::literal_f128(f, teks.as_deref()), ty: JrgType::F128 };
        let k128 = self.kotak_any(&c128, span)?;
        let (q, r2) = (self.fresh("litk."), self.fresh("litk."));
        self.emit(format!("{} = icmp eq i32 {}, {}", q, tag.text, super::codegen_any::TAG_F128));
        self.emit(format!("{} = select i1 {}, %JrgAny {}, %JrgAny {}", r2, q, k128.text, r));
        Ok(Val { text: r2, ty: JrgType::Any })
    }

    pub(crate) fn bandingkan_eq_literal(&mut self, lv: Val, lit: &LitKind, span: Span) -> Result<Val, String> {
        let rhs = expr_dari_lit_pola(lit, span);
        let rhs_malleable = is_malleable_literal(&rhs);
        let (h, boleh_koersi) = match lit {
            LitKind::Int(n, _) if lv.ty.is_int() => {
                let val = *n as i128;
                let (lo, hi) = super::codegen_konversi::jangkauan(&lv.ty);
                if val >= lo && val <= hi {
                    (Some(lv.ty.clone()), true)
                } else if val >= i64::MIN as i128 && val <= i64::MAX as i128 {
                    (None, false)
                } else {
                    (Some(JrgType::I128), false)
                }
            }
            _ => {
                let h = Self::petunjuk_biner(&lv.ty);
                let ok = h.is_some();
                (h, ok)
            }
        };
        let rv = self.codegen_expr(&rhs, h.as_ref())?;
        let rv = if rhs_malleable {
            self.koersi_dengan_lawan(&BinaryOp::Eq, &rhs, rv, &lv.ty, boleh_koersi)
        } else { rv };
        self.gabung_biner_nilai(&BinaryOp::Eq, lv, None, rv, Some(&rhs), false, span)
    }

    /// Bulat lawan pecahan: yang bulat NAIK jadi pecahan, aturan acuan — `1 + 2.5` = 3.5 dan
    /// `1 < 1.5` = true. Dulu literal pecahannya dipotong ke `int` tanpa kata.
    pub(crate) fn naikkan_campuran(&mut self, lv: Val, rv: Val) -> (Val, Val) {
        if lv.ty.is_int() && rv.ty.is_float() {
            let t = rv.ty.clone();
            (self.coerce_longgar(&lv, &t), rv)
        } else if lv.ty.is_float() && rv.ty.is_int() {
            let t = lv.ty.clone();
            let r = self.coerce_longgar(&rv, &t);
            (lv, r)
        } else {
            (lv, rv)
        }
    }

    /// Layani operator awalan lewat metode milik pengguna.
    fn operator_pengguna_unary(
        &mut self,
        op: &UnaryOp,
        v: &Val,
        span: Span,
    ) -> Result<Option<Val>, String> {
        use crate::interpreter::operator as op_tabel;
        let Some(metode) = op_tabel::nama_unary(op) else { return Ok(None) };
        let nama = match &v.ty {
            JrgType::Struct(n) | JrgType::Enum(n) => n.clone(),
            _ => return Ok(None),
        };
        let Some(decl) = self.tables.find_method(&nama, metode).cloned() else { return Ok(None) };
        let place = self.spill_to_place(v);
        Ok(Some(self.panggil_operator(&nama, &decl, &place, &v.ty, None, span)?))
    }

    /// Layani operator biner lewat metode milik pengguna, kalau tipenya punya.
    pub(crate) fn operator_pengguna_biner(
        &mut self,
        op: &BinaryOp,
        lv: &Val,
        rv: &Val,
        span: Span,
    ) -> Result<Option<Val>, String> {
        use crate::interpreter::operator as op_tabel;
        let Some(metode) = op_tabel::nama_biner(op) else { return Ok(None) };
        let nama = match &lv.ty {
            JrgType::Struct(n) | JrgType::Enum(n) => n.clone(),
            _ => return Ok(None),
        };
        let Some(decl) = self.tables.find_method(&nama, metode).cloned() else { return Ok(None) };

        let place = self.spill_to_place(lv);
        let hasil = self.panggil_operator(&nama, &decl, &place, &lv.ty, Some(rv.clone()), span)?;

        if op_tabel::pakai_eq(op) {
            if hasil.ty != JrgType::Bool {
                return Err(format!("[{}:{}] {}", span.lo.0, span.hi.0,
                    op_tabel::pesan_hasil(&nama, metode, "bool", &hasil.ty.display_name())));
            }
            if matches!(op, BinaryOp::Ne) {
                // `bool` di backend ini diwakili `i8`, bukan `i1` — lewat
                // `to_i1`/`from_i1` supaya tidak ada representasi kedua.
                let i1 = self.to_i1(&hasil);
                let r = self.fresh("opne.");
                self.emit(format!("{} = xor i1 {}, true", r, i1));
                return Ok(Some(self.from_i1(&r)));
            }
            return Ok(Some(hasil));
        }
        if op_tabel::pakai_cmp(op) {
            if !hasil.ty.is_int() {
                return Err(format!("[{}:{}] {}", span.lo.0, span.hi.0,
                    op_tabel::pesan_hasil(&nama, metode, "int", &hasil.ty.display_name())));
            }
            // Hasil `cmp` ditafsirkan di IR, bukan di Rust: nilainya baru ada
            // saat program jalan.
            let pred = match op {
                BinaryOp::Lt => "slt", BinaryOp::Le => "sle",
                BinaryOp::Gt => "sgt", _ => "sge",
            };
            let r = self.fresh("opcmp.");
            self.emit(format!("{} = icmp {} {} {}, 0", r, pred, hasil.ty.llvm_ty(), hasil.text));
            return Ok(Some(self.from_i1(&r)));
        }
        Ok(Some(hasil))
    }

    /// Gabungkan dua nilai yang SUDAH diturunkan dengan sebuah operator.
    pub fn gabung_nilai(&mut self, op: &BinaryOp, lv: Val, rv: Val, span: Span)
        -> Result<Val, String>
    {
        //
        // Diputuskan di sini, SESUDAH kedua sisi punya tipe nyata, jadi tidak
        // ada bentuk yang bisa lolos hanya karena `peek` tidak mengenalinya.
        if lv.ty == JrgType::Str || rv.ty == JrgType::Str {
            match op {
                // `s + rune`: rune ditulis ke penyangga stack, bukan teks arena baru — kalau tidak, `s` bukan
                // lagi alokasi arena terakhir dan `s = s + c` menyalin seluruh `s` tiap langkah (kuadrat).
                BinaryOp::Add if lv.ty == JrgType::Str && rv.ty == JrgType::Rune => {
                    self.ensure_extern("declare i64 @jrg_rune_utf8(i32, ptr)", "jrg_rune_utf8");
                    let buf = self.alloca_raw("rbuf.", "[4 x i8]", Some(1));
                    let (n, a, b) = (self.fresh("rbn."), self.fresh("rbs."), self.fresh("rbs."));
                    self.emit(format!("{} = call i64 @jrg_rune_utf8(i32 {}, ptr {})", n, rv.text, buf));
                    self.emit(format!("{} = insertvalue %JrgStr undef, ptr {}, 0", a, buf));
                    self.emit(format!("{} = insertvalue %JrgStr {}, i64 {}, 1", b, a, n));
                    return self.str_concat(&lv, &Val { text: b, ty: JrgType::Str });
                }
                BinaryOp::Add => {
                    let l = self.jadikan_string(&lv, span)?;
                    let r = self.jadikan_string(&rv, span)?;
                    return self.str_concat(&l, &r);
                }
                // `"ab" * 3` dan `3 * "ab"` — dua arah.
                BinaryOp::Mul => {
                    let (sv, nv) = if lv.ty == JrgType::Str { (lv, rv) } else { (rv, lv) };
                    if sv.ty != JrgType::Str || !nv.ty.is_int() {
                        return Err(super::galat::tandai(span, format!(
                            "`*` antara `{}` dan `{}` tidak berarti apa-apa\n\
                             bantuan: `str * n` mengulang stringnya sebanyak n kali",
                            sv.ty.display_name(), nv.ty.display_name()
                        )));
                    }
                    return self.ulang_string(&sv, &nv);
                }
                _ => {}
            }
        }

        // ── konkatenasi array ─────────────────────────────────────────────
        // Jenis elemen yang berganti (`[]bertag + []int`): dua sisinya jadi array bertag, seperti
        // dict (#861) — dulu ditolak "tipe elemennya beda".
        let (lv, rv) = match (&lv.ty, &rv.ty) {
            (JrgType::Array(a, _) | JrgType::Slice(a), JrgType::Array(b, _) | JrgType::Slice(b))
                if *op == BinaryOp::Add && a != b && (super::codegen_any::ganti_jenis_isi(a, b)
                    || super::codegen_any::ganti_jenis_isi(b, a)) => {
                let any = JrgType::Slice(Box::new(JrgType::Any));
                (self.coerce(&lv, &any), self.coerce(&rv, &any))
            }
            _ => (lv, rv),
        };
        if *op == BinaryOp::Add {
            let elem_dari = |t: &JrgType| match t {
                JrgType::Array(e, _) | JrgType::Slice(e) => Some((**e).clone()),
                _ => None,
            };
            if let (Some(le), Some(re)) = (elem_dari(&lv.ty), elem_dari(&rv.ty)) {
                if le != re {
                    return Err(super::galat::tandai(span, format!(
                        "tidak bisa menyambung array `{}` dengan `{}` — tipe elemennya beda",
                        le.display_name(), re.display_name()
                    )));
                }
                // Dua array berukuran tetap: panjang hasilnya diketahui saat
                // KOMPILASI, jadi hasilnya tetap `[N x T]` dan tidak perlu
                // menyentuh heap sama sekali.
                if let (JrgType::Array(_, ln), JrgType::Array(_, rn)) = (&lv.ty, &rv.ty) {
                    let (ln, rn) = (*ln, *rn);
                    return self.sambung_array(&lv, &rv, &le, ln, rn);
                }
                // Begitu salah satu sisinya slice, panjang hasilnya baru diketahui saat
                // JALAN — dan itulah yang membuat array bertumbuh mungkin: `a = a + [x]` …
                return self.sambung_slice(&lv, &rv, &le, span);
            }
        }

        // `nil` dibandingkan dengan apa pun.
        if matches!(op, BinaryOp::Eq | BinaryOp::Ne)
            && (lv.ty == JrgType::Nil || rv.ty == JrgType::Nil)
        {
            // Nilai bertag: `nil`-nya ada di tag, dibaca saat jalan (dulu selalu dijawab `false`).
            let lain = if lv.ty == JrgType::Nil { &rv } else { &lv };
            if lain.ty == JrgType::Any {
                let tag = self.tag_any(lain);
                let r = self.fresh("nilq.");
                let pred = if matches!(op, BinaryOp::Eq) { "eq" } else { "ne" };
                self.emit(format!("{} = icmp {} i32 {}, {}", r, pred, tag.text, super::codegen_any::TAG_NIL));
                return Ok(self.from_i1(&r));
            }
            let sama = lv.ty == JrgType::Nil && rv.ty == JrgType::Nil;
            let hasil = if matches!(op, BinaryOp::Eq) { sama } else { !sama };
            return Ok(Val {
                text: if hasil { "1" } else { "0" }.to_string(),
                ty: JrgType::Bool,
            });
        }

        // `()` lawan nilai bertipe lain: `==` lintas tipe menjawab `false`, seperti
        // acuan. Tanpa ini literal angka menyesuaikan diri ke `()` lewat `coerce`,
        // dan `kosong() == 6` dikompilasi jadi konstanta `true`.
        if matches!(op, BinaryOp::Eq | BinaryOp::Ne)
            && (lv.ty == JrgType::Unit) != (rv.ty == JrgType::Unit)
            && lv.ty != JrgType::Any && rv.ty != JrgType::Any
        {
            let hasil = matches!(op, BinaryOp::Ne);
            return Ok(Val {
                text: if hasil { "1" } else { "0" }.to_string(),
                ty: JrgType::Bool,
            });
        }

        // Array berukuran tetap dibandingkan dengan slice: yang dibandingkan ISINYA,
        // jadi keduanya diratakan jadi slice lebih dulu.
        let (lv, rv) = if matches!(op, BinaryOp::Eq | BinaryOp::Ne) {
            match (&lv.ty, &rv.ty) {
                (JrgType::Array(a, _), JrgType::Slice(b)) if a == b => {
                    let t = JrgType::Slice(a.clone());
                    let l = self.coerce_longgar(&lv, &t);
                    (l, rv)
                }
                (JrgType::Slice(a), JrgType::Array(b, _)) if a == b => {
                    let t = JrgType::Slice(a.clone());
                    let r = self.coerce_longgar(&rv, &t);
                    (lv, r)
                }
                _ => (lv, rv),
            }
        } else {
            (lv, rv)
        };

        // Salah satu sisi bertag: yang lain dikotak, lalu keduanya dibandingkan
        // lewat jalur kotak — yang membandingkan TAG dulu, baru isinya sesuai …
        let (lv, rv) = if lv.ty == JrgType::Any || rv.ty == JrgType::Any {
            let l = self.coerce(&lv, &JrgType::Any);
            let r = self.coerce(&rv, &JrgType::Any);
            (l, r)
        } else { (lv, rv) };

        // `f128` lawan bilangan apa pun: aritmetika dan bandingan lewat C (`codegen_f128`), sisi lain dinaikkan.
        let angka = |t: &JrgType| t.is_numeric() || *t == JrgType::F128;
        if (lv.ty == JrgType::F128 || rv.ty == JrgType::F128) && angka(&lv.ty) && angka(&rv.ty) {
            return self.biner_f128(op, &lv, &rv, span);
        }

        // Dua tuple yang cuma beda lebar bilangan isinya (`(f32, int)` lawan `(float, int)`): dilebarkan per elemen.
        let (lv, rv) = match Self::lebar_bersama(&lv.ty, &rv.ty) {
            Some(t @ JrgType::Tuple(_)) if matches!(op, BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le
                | BinaryOp::Gt | BinaryOp::Ge) => (self.lebarkan_tuple(&lv, &t), self.lebarkan_tuple(&rv, &t)),
            _ => (lv, rv),
        };
        // Dua array yang cuma beda PANJANG (atau array lawan slice) tetap terbanding: sebagai slice.
        let sebagai_slice = |t: &JrgType| match t {
            JrgType::Array(e, _) | JrgType::Slice(e) => Some(JrgType::Slice(Box::new(super::codegen_any::luruh(e)))),
            _ => None,
        };
        let elemen = |t: &JrgType| match t { JrgType::Slice(e) => Some((**e).clone()), _ => None };
        let (lv, rv) = match (sebagai_slice(&lv.ty), sebagai_slice(&rv.ty)) {
            (Some(a), Some(b)) if a == b && lv.ty != rv.ty => (self.coerce_longgar(&lv, &a), self.coerce_longgar(&rv, &b)),
            // Elemen bulat beda lebar/tanda (`[]uint` lawan `[]int`): dilebarkan per elemen ke tipe yang memuat keduanya,
            // seperti operator banding atas dua bulat; jalur kotak di bawah menolak `u64` di atas 2^63.
            (Some(a), Some(b)) if matches!(op, BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge)
                && elemen(&a).zip(elemen(&b)).and_then(|(x, y)| Self::lebar_bersama(&x, &y)).is_some() => {
                let (ea, eb) = (elemen(&a).unwrap(), elemen(&b).unwrap());
                let t = Self::lebar_bersama(&ea, &eb).unwrap();
                let (la, rb) = (self.coerce_longgar(&lv, &a), self.coerce_longgar(&rv, &b));
                match (self.ubah_tiap_elemen(&la, &ea, &t), self.ubah_tiap_elemen(&rb, &eb, &t)) {
                    (Some(x), Some(y)) => (x, y),
                    _ => (self.coerce(&lv, &JrgType::Any), self.coerce(&rv, &JrgType::Any)),
                }
            }
            // Elemen berjenis lain (`[2] > [1.5]`, `[1] != ["a"]`): dibandingkan lewat jalur kotak per elemen, seperti
            // acuan — dulu ditolak saat kompilasi ("`float` sebagai `int`").
            (Some(a), Some(b)) if a != b && matches!(op, BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le
                | BinaryOp::Gt | BinaryOp::Ge) => (self.coerce(&lv, &JrgType::Any), self.coerce(&rv, &JrgType::Any)),
            _ => (lv, rv),
        };

        // Dua bilangan bulat beda lebar atau tanda: dibandingkan NILAINYA, di lebar yang
        // memuat keduanya — acuan cuma punya satu bilangan bulat.
        let banding = matches!(op, BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge);
        if banding && lv.ty != rv.ty && lv.ty.is_int() && rv.ty.is_int() {
            let lebar = lv.ty.int_bits().unwrap_or(64).max(rv.ty.int_bits().unwrap_or(64)) * 2;
            let mut lebarkan = |v: &Val| {
                let r = self.fresh("lbr.");
                let cara = if v.ty.is_signed_int() { "sext" } else { "zext" };
                self.emit(format!("{} = {} {} {} to i{}", r, cara, v.ty.llvm_ty(), v.text, lebar));
                r
            };
            let (l, r) = (lebarkan(&lv), lebarkan(&rv));
            let pred = match op {
                BinaryOp::Eq => "eq", BinaryOp::Ne => "ne", BinaryOp::Lt => "slt",
                BinaryOp::Le => "sle", BinaryOp::Gt => "sgt", _ => "sge",
            };
            let h = self.fresh("ic.");
            self.emit(format!("{} = icmp {} i{} {}, {}", h, pred, lebar, l, r));
            return Ok(self.from_i1(&h));
        }

        // Aritmetika atas dua bilangan bulat beda lebar atau tanda: dikerjakan di tipe
        // terkecil yang memuat keduanya, dengan pemeriksaan luapan milik tipe itu.
        let (lv, rv) = match Self::int_bersama(&lv.ty, &rv.ty) {
            Some(t) if !banding && !matches!(op, BinaryOp::Shl | BinaryOp::Shr)
                && !(*op == BinaryOp::Pow && lv.ty == JrgType::U64) =>
                (self.coerce_longgar(&lv, &t), self.coerce_longgar(&rv, &t)),
            _ => (lv, rv),
        };
        // Rencana pecahan (aturan A): dua lebar pecahan dihitung dan dibandingkan di yang LEBIH lebar — `f32` → `f64`
        // tepat, jadi tidak ada pembulatan diam-diam.
        let (lv, rv) = if lv.ty.is_float() && rv.ty.is_float() && lv.ty != rv.ty {
            (self.coerce_longgar(&lv, &JrgType::F64), self.coerce_longgar(&rv, &JrgType::F64))
        } else { (lv, rv) };

        if matches!(lv.ty, JrgType::Vektor(_)) || matches!(rv.ty, JrgType::Vektor(_)) {
            return self.op_vektor(op, &lv, &rv, span);
        }
        if let Some(v) = Self::banding_beda_golongan(op, &lv.ty, &rv.ty) { return Ok(v); }
        // `<<`/`>>`: jumlah bulat bertipe apa pun — `geser_terperiksa` memeriksanya di tipenya sendiri (dulu `a >> n` atas
        // `a: i128`, `n: int` ditolak saat kompilasi).
        let geser_bulat = matches!(op, BinaryOp::Shl | BinaryOp::Shr) && lv.ty.is_int() && rv.ty.is_int();
        if lv.ty != rv.ty && !geser_bulat && !(*op == BinaryOp::Pow && lv.ty == JrgType::U64 && rv.ty.is_int()) {
            // Kalimat BERSAMA, dan tipenya ditulis dengan nama BAHASA (`int`, bukan
            // `i64`).
            let (mut ki, mut ka) = (lv.ty.nama_typeof(), rv.ty.nama_typeof());
            // Dua lebar yang sama-sama `int` bagi `typeof`: sebut lebarnya, atau kalimatnya menipu.
            if ki == ka { ki = lv.ty.display_name(); ka = rv.ty.display_name(); }
            let pesan = match op {
                BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge =>
                    crate::interpreter::pesan_banding(&ki, &ka),
                _ => crate::interpreter::pesan_op_biner(
                        crate::interpreter::operator::simbol_biner(op), &ki, &ka),
            };
            return Err(crate::llvm::galat::tandai(span, pesan));
        }

        match op {
            BinaryOp::Pow => self.pow_binop(&lv, &rv, span),
            BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge =>
                self.cmp_binop(op, &lv, &rv, span),
            BinaryOp::Chan => Err("operator channel tidak didukung".into()),
            _ => self.arith_binop(op, &lv, &rv, span),
        }
    }

    fn codegen_short_circuit(&mut self, op: &BinaryOp, lhs: &Expr, rhs: &Expr, _span: Span) -> Result<Val, String> {
        let lv = self.codegen_expr(lhs, Some(&JrgType::Bool))?;
        let lv = self.coerce_longgar(&lv, &JrgType::Bool);
        let li1 = self.to_i1(&lv);
        let rhs_lbl = self.fresh_label("sc.rhs.");
        let skip_lbl = self.fresh_label("sc.skip.");
        let merge_lbl = self.fresh_label("sc.merge.");
        let slot = self.alloca_raw("sc.slot.", "i8", Some(1));
        if *op == BinaryOp::And {
            self.terminate(format!("br i1 {}, label %{}, label %{}", li1, rhs_lbl, skip_lbl));
        } else {
            self.terminate(format!("br i1 {}, label %{}, label %{}", li1, skip_lbl, rhs_lbl));
        }

        self.start_block(skip_lbl);
        self.emit(format!("store i8 {}, ptr {}", if *op == BinaryOp::And { "0" } else { "1" }, slot));
        self.terminate(format!("br label %{}", merge_lbl));

        self.start_block(rhs_lbl);
        let rv = self.codegen_expr(rhs, Some(&JrgType::Bool))?;
        let rv = self.coerce_longgar(&rv, &JrgType::Bool);
        if !self.is_terminated() {
            self.emit(format!("store i8 {}, ptr {}", rv.text, slot));
            self.terminate(format!("br label %{}", merge_lbl));
        }

        self.start_block(merge_lbl);
        Ok(self.load_place(&slot, &JrgType::Bool))
    }

    pub fn arith_binop(&mut self, op: &BinaryOp, lv: &Val, rv: &Val, span: Span) -> Result<Val, String> {
        // Salah satu sisinya bertag: golongannya dibaca saat jalan, lalu tiap cabang
        // memanggil BALIK fungsi ini dengan nilai yang sudah telanjang.
        if lv.ty == JrgType::Any || rv.ty == JrgType::Any {
            return self.arith_any(op, lv, rv, span);
        }
        // `"n=" + 5` dan `5 + "=n"` dua-duanya sah dan mengonversi sisi yang bukan
        // string.
        if lv.ty == JrgType::Str || rv.ty == JrgType::Str {
            if *op == BinaryOp::Add {
                let l = self.jadikan_string(lv, span)?;
                let r = self.jadikan_string(rv, span)?;
                return self.str_concat(&l, &r);
            }
            if let Some(v) = Self::banding_beda_golongan(op, &lv.ty, &rv.ty) { return Ok(v); }
            return Err(crate::llvm::galat::tandai(span, crate::interpreter::pesan_op_biner(
                crate::interpreter::operator::simbol_biner(op),
                &lv.ty.nama_typeof(), &rv.ty.nama_typeof())));
        }
        if lv.ty.is_float() {
            let instr = match op {
                BinaryOp::Add => "fadd", BinaryOp::Sub => "fsub", BinaryOp::Mul => "fmul",
                BinaryOp::Div => "fdiv", BinaryOp::Rem => "frem",
                _ => return Err(format!("operator `{:?}` tidak berlaku untuk float", op)),
            };
            let r = self.fresh("f.");
            self.emit(format!(
                "{} = {}{} {} {}, {}",
                r,
                instr,
                self.fast_math_flag(),
                lv.ty.llvm_ty(),
                lv.text,
                rv.text
            ));
            return Ok(Val { text: r, ty: lv.ty.clone() });
        }
        if !lv.ty.is_int() {
            return Err(format!("operator aritmetika/bitwise tidak berlaku untuk tipe `{}`", lv.ty));
        }
        if *op == BinaryOp::AndNot {
            let notr = self.fresh("not.");
            self.emit(format!("{} = xor {} {}, -1", notr, rv.ty.llvm_ty(), rv.text));
            let r = self.fresh("andnot.");
            self.emit(format!("{} = and {} {}, {}", r, lv.ty.llvm_ty(), lv.text, notr));
            return Ok(Val { text: r, ty: lv.ty.clone() });
        }
        let signed = lv.ty.is_signed_int();
        if matches!(op, BinaryOp::Div | BinaryOp::Rem) {
            self.emit_div_zero_check(lv, rv, *op == BinaryOp::Rem);
        }
        if matches!(op, BinaryOp::Shl | BinaryOp::Shr) {
            return Ok(self.geser_terperiksa(lv, rv, *op == BinaryOp::Shl));
        }
        let instr = match (op, signed) {
            (BinaryOp::Add, _) => "add", (BinaryOp::Sub, _) => "sub", (BinaryOp::Mul, _) => "mul",
            (BinaryOp::Div, true) => "sdiv", (BinaryOp::Div, false) => "udiv",
            (BinaryOp::Rem, true) => "srem", (BinaryOp::Rem, false) => "urem",
            (BinaryOp::BitAnd, _) => "and", (BinaryOp::BitOr, _) => "or", (BinaryOp::BitXor, _) => "xor",
            (BinaryOp::Shl, _) => "shl",
            (BinaryOp::Shr, true) => "ashr", (BinaryOp::Shr, false) => "lshr",
            _ => return Err(format!("operator `{:?}` tidak dikenal untuk integer", op)),
        };
        if matches!(op, BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul) {
            return Ok(self.hitung_terperiksa(op, lv, rv));
        }
        let pembagi = if signed && matches!(op, BinaryOp::Div | BinaryOp::Rem) {
            self.bagi_min_negatif_satu(op, lv, rv)
        } else { rv.text.clone() };
        let r = self.fresh("i.");
        self.emit(format!("{} = {} {} {}, {}", r, instr, lv.ty.llvm_ty(), lv.text, pembagi));
        Ok(Val { text: r, ty: lv.ty.clone() })
    }

    /// `MIN / -1` dan `MIN % -1` tak terdefinisi di `sdiv`/`srem`: `/` gagal dengan kalimat luapan,
    /// `%` membagi dengan 1 (sisanya memang 0). Pembagi literal selain -1 tidak diperiksa.
    fn bagi_min_negatif_satu(&mut self, op: &BinaryOp, lv: &Val, rv: &Val) -> String {
        if rv.text.parse::<i64>().is_ok_and(|k| k != -1) { return rv.text.clone(); }
        let t = lv.ty.llvm_ty();
        let m1 = self.fresh("neg1.");
        self.emit(format!("{} = icmp eq {} {}, -1", m1, t, rv.text));
        if *op == BinaryOp::Rem {
            let d = self.fresh("pembagi.");
            self.emit(format!("{} = select i1 {}, {} 1, {} {}", d, m1, t, t, rv.text));
            return d;
        }
        let bit = lv.ty.int_bits().unwrap_or(64);
        // `i128`: MIN-nya `i128::MIN`, bukan `i64::MIN` — dulu `i128::MIN / -1` lolos ke `sdiv` (UB) (AGI-20261119-49).
        let min = if bit >= 128 { i128::MIN } else { -(1i128 << (bit - 1)) };
        let mn = self.fresh("min.");
        self.emit(format!("{} = icmp eq {} {}, {}", mn, t, lv.text, min));
        let both = self.fresh("luber.");
        self.emit(format!("{} = and i1 {}, {}", both, m1, mn));
        let bad = self.fresh_label("luber.");
        let ok = self.fresh_label("muat.");
        self.terminate_unlikely_true(&both, &bad, &ok);
        self.start_block(bad);
        if bit > 64 { self.panik_luber128(lv, rv, 3); } else {
        let (a, b) = (self.ke_i64_tampil(lv), self.ke_i64_tampil(rv));
        self.ensure_extern(
            "declare void @jrg_panic_luber(i64, i64, i32, i32, i32) cold nounwind noreturn",
            "jrg_panic_luber",
        );
        self.emit(format!("call void @jrg_panic_luber(i64 {}, i64 {}, i32 3, i32 {}, i32 1)", a, b, bit));
        }
        self.terminate("unreachable".to_string());
        self.start_block(ok);
        rv.text.clone()
    }

    /// `+`/`-`/`*` bilangan bulat dengan luapan DIPERIKSA (Fase LEBAR-LLVM): dulu membungkus
    /// diam-diam di lebar tipenya (`9223372036854775807 + 1` jadi negatif), sementara dua mesin
    /// lain menghitung di 128 bit. Yang sengaja membungkus menulis `math::wrap_*`.
    pub(crate) fn hitung_terperiksa(&mut self, op: &BinaryOp, lv: &Val, rv: &Val) -> Val {
        self.hitung_terperiksa_awal(op, lv, rv, "")
    }

    /// `awal`: nama builtin di depan kalimat luapannya (`atomic::add: `), seperti di acuan.
    pub(crate) fn hitung_terperiksa_awal(&mut self, op: &BinaryOp, lv: &Val, rv: &Val, awal: &str) -> Val {
        self.hitung_terperiksa_inti(op, lv, rv, awal, None)
    }

    /// `0 - x` yang ditulis pemakai sebagai `-x` (kode 4) atau `math::abs(x)` (kode 5): kalimatnya menyebut tulisan itu.
    pub(crate) fn negasi_terperiksa(&mut self, v: &Val, kode: i32) -> Val {
        let nol = Val { text: "0".into(), ty: v.ty.clone() };
        self.hitung_terperiksa_inti(&BinaryOp::Sub, &nol, v, "", Some(kode))
    }

    fn hitung_terperiksa_inti(&mut self, op: &BinaryOp, lv: &Val, rv: &Val, awal: &str, tampil: Option<i32>) -> Val {
        let t = lv.ty.llvm_ty();
        let bertanda = lv.ty.is_signed_int();
        let (nama, kode) = match op {
            BinaryOp::Add => ("add", 0), BinaryOp::Sub => ("sub", 1), _ => ("mul", 2),
        };
        let kode = tampil.unwrap_or(kode);
        let intr = format!("llvm.{}{}.with.overflow.{}", if bertanda { "s" } else { "u" }, nama, t);
        self.ensure_extern(&format!("declare {{ {}, i1 }} @{}({}, {})", t, intr, t, t), &intr);
        let p = self.fresh("cek.");
        self.emit(format!("{} = call {{ {}, i1 }} @{}({} {}, {} {})", p, t, intr, t, lv.text, t, rv.text));
        let r = self.fresh("i.");
        self.emit(format!("{} = extractvalue {{ {}, i1 }} {}, 0", r, t, p));
        let o = self.fresh("luber.");
        self.emit(format!("{} = extractvalue {{ {}, i1 }} {}, 1", o, t, p));
        let bad = self.fresh_label("luber.");
        let ok = self.fresh_label("muat.");
        self.terminate_unlikely_true(&o, &bad, &ok);
        self.start_block(bad);
        if lv.ty.int_bits().unwrap_or(64) > 64 && awal.is_empty() {
            self.panik_luber128(lv, rv, kode);
            self.terminate("unreachable".to_string());
            self.start_block(ok);
            let f = self.fresh("i.");
            self.emit(format!("{} = {} {} {} {}, {}", f, nama, if bertanda { "nsw" } else { "nuw" }, t, lv.text, rv.text));
            let _ = r;
            return Val { text: f, ty: lv.ty.clone() };
        }
        let (a, b) = (self.ke_i64_tampil(lv), self.ke_i64_tampil(rv));
        let ekor = format!("i64 {}, i64 {}, i32 {}, i32 {}, i32 {}",
            a, b, kode, lv.ty.int_bits().unwrap_or(64), if bertanda { 1 } else { 0 });
        if awal.is_empty() {
            self.ensure_extern(
                "declare void @jrg_panic_luber(i64, i64, i32, i32, i32) cold nounwind noreturn",
                "jrg_panic_luber",
            );
            self.emit(format!("call void @jrg_panic_luber({})", ekor));
        } else {
            self.ensure_extern(
                "declare void @jrg_panic_luber_awal(ptr, i64, i64, i64, i32, i32, i32) cold nounwind noreturn",
                "jrg_panic_luber_awal",
            );
            let s = self.intern_string(awal);
            let (sp, sl) = self.split_str(&s);
            self.emit(format!("call void @jrg_panic_luber_awal(ptr {}, i64 {}, {})", sp, sl, ekor));
        }
        self.terminate("unreachable".to_string());
        self.start_block(ok);
        // Hasilnya dihitung ulang dengan `nsw`/`nuw` di blok yang sudah lolos pemeriksaan (sama persis, karena luapan di
        // sini mustahil): hasil `with.overflow` tidak membawa fakta itu. Fase 6d: `call_recursion` −8,5% jam,
        // `match_dispatch` +2,8% (LLVM jadi mengubah rantai `if` ke `select`), total sembilan kernel −1,5%.
        let f = self.fresh("i.");
        self.emit(format!("{} = {} {} {} {}, {}", f, nama, if bertanda { "nsw" } else { "nuw" }, t, lv.text, rv.text));
        let _ = r;
        Val { text: f, ty: lv.ty.clone() }
    }

    /// Jumlah/indeks bulat sebagai `i64`, DIJENUHKAN: `u64`/`i128` di luar 64 bit jadi `i64::MAX`/`MIN`, jadi pemeriksaan
    /// batas sesudahnya menolak atau menjepitnya seperti acuan, bukan membaca bit bawahnya (AGI-20261119-49, -20-02).
    pub(crate) fn jenuh_i64(&mut self, nv: &Val) -> Val {
        if !matches!(nv.ty, JrgType::U64 | JrgType::I128 | JrgType::U128) { return self.coerce_longgar(nv, &JrgType::lebar_mesin()); }
        let t = nv.ty.llvm_ty();
        let unsigned = !nv.ty.is_signed_int();
        let (a, b, s1, s2) = (self.fresh("jnh."), self.fresh("jnh."), self.fresh("jnh."), self.fresh("jnh."));
        self.emit(format!("{} = icmp {} {} {}, 9223372036854775807", a, if unsigned { "ugt" } else { "sgt" }, t, nv.text));
        let p = self.coerce_longgar(nv, &JrgType::lebar_mesin());
        self.emit(format!("{} = select i1 {}, i64 9223372036854775807, i64 {}", s1, a, p.text));
        if unsigned { return Val { text: s1, ty: JrgType::lebar_mesin() }; }
        self.emit(format!("{} = icmp slt {} {}, -9223372036854775808", b, t, nv.text));
        self.emit(format!("{} = select i1 {}, i64 -9223372036854775808, i64 {}", s2, b, s1));
        Val { text: s2, ty: JrgType::lebar_mesin() }
    }

    /// `v` sebagai `i64` untuk operator yang dihitung 64 bit; `u64`/`i128`/`u128` yang tidak muat ditolak saat jalan.
    pub(crate) fn ke_i64_terperiksa(&mut self, v: &Val, op: &str) -> Val {
        if matches!(v.ty, JrgType::U64 | JrgType::I128 | JrgType::U128) {
            let t = v.ty.llvm_ty();
            let (a, b, c) = (self.fresh("k64."), self.fresh("k64."), self.fresh("k64."));
            let unsigned = !v.ty.is_signed_int();
            self.emit(format!("{} = icmp {} {} {}, 9223372036854775807", a, if unsigned { "ugt" } else { "sgt" }, t, v.text));
            if unsigned { self.emit(format!("{} = or i1 false, false", b)); }
            else { self.emit(format!("{} = icmp slt {} {}, -9223372036854775808", b, t, v.text)); }
            self.emit(format!("{} = or i1 {}, {}", c, a, b));
            let pesan = format!("`{}` atas bilangan {} di luar 64 bit bertanda belum didukung backend `--emit-llvm` — \
                jalankan tanpa `--emit-llvm`", op, super::codegen_konversi::PENANDA);
            let vv = v.clone();
            self.gagal_bila(&c, |cg| cg.panik_sisip(&pesan, &super::codegen_konversi::Cetak::Bulat(vv)));
        }
        self.coerce_longgar(v, &JrgType::lebar_mesin())
    }

    /// Perlebar bilangan bulat ke `i64` untuk dicetak di kalimat galat.
    /// Luapan 128 bit: operan dikirim utuh ke `@jrg_panic_luber128` (dulu dipotong ke 64 bit, `MAX + 1` tertulis `-1 + 1`).
    fn panik_luber128(&mut self, lv: &Val, rv: &Val, kode: i32) {
        self.ensure_extern("declare void @jrg_panic_luber128(i64, i64, i64, i64, i32, i32) cold nounwind noreturn",
            "jrg_panic_luber128");
        let mut kata = Vec::new();
        for v in [lv, rv] {
            let w = if v.ty.int_bits().unwrap_or(64) > 64 { v.text.clone() } else {
                let r = self.fresh("lbr.");
                let cara = if v.ty.is_signed_int() { "sext" } else { "zext" };
                self.emit(format!("{} = {} {} {} to i128", r, cara, v.ty.llvm_ty(), v.text));
                r
            };
            let (lo, sh, hi) = (self.fresh("lo."), self.fresh("sh."), self.fresh("hi."));
            self.emit(format!("{} = trunc i128 {} to i64", lo, w));
            self.emit(format!("{} = lshr i128 {}, 64", sh, w));
            self.emit(format!("{} = trunc i128 {} to i64", hi, sh));
            kata.push(format!("i64 {}, i64 {}", lo, hi));
        }
        let bertanda = if lv.ty.is_signed_int() { 1 } else { 0 };
        self.emit(format!("call void @jrg_panic_luber128({}, {}, i32 {}, i32 {})", kata[0], kata[1], kode, bertanda));
    }

    fn ke_i64_tampil(&mut self, v: &Val) -> String {
        let t = v.ty.llvm_ty();
        if t == "i64" { return v.text.clone(); }
        let r = self.fresh("lebar.");
        let cara = if v.ty.int_bits().unwrap_or(64) > 64 { "trunc" }
            else if v.ty.is_signed_int() { "sext" } else { "zext" };
        self.emit(format!("{} = {} {} {} to i64", r, cara, t, v.text));
        r
    }

    /// `<<`/`>>` dengan jumlah geseran DIPERIKSA. Geseran sebesar lebar tipenya atau lebih
    /// adalah poison di LLVM: `1 << 70` dulu menjawab `1` dan `8 >> -1` menjawab `1`.
    fn geser_terperiksa(&mut self, lv: &Val, rv: &Val, ke_kiri: bool) -> Val {
        let t = lv.ty.llvm_ty();
        let bit = lv.ty.int_bits().unwrap_or(64);
        let signed = lv.ty.is_signed_int();
        // Jumlahnya diperiksa di TIPENYA SENDIRI sebelum disamakan: tak bertanda tidak pernah negatif, dan yang lebih
        // lebar dari kirinya tidak boleh dipotong dulu (AGI-20261119-49).
        let (rt, rbit, rsigned) = (rv.ty.llvm_ty(), rv.ty.int_bits().unwrap_or(64), rv.ty.is_signed_int());
        let (neg, lebar, besar) = (self.fresh("gs.neg."), self.fresh("gs.lbr."), self.fresh("gs.bsr."));
        if rsigned { self.emit(format!("{} = icmp slt {} {}, 0", neg, rt, rv.text)); }
        else { self.emit(format!("{} = or i1 false, false", neg)); }
        // Konstanta `bit` harus muat di tipe jumlahnya; kalau tidak, jumlah yang tak negatif selalu lebih kecil.
        let maks_r: i128 = if rbit >= 127 { i128::MAX } else if rsigned { (1i128 << (rbit - 1)) - 1 } else { (1i128 << rbit) - 1 };
        if (bit as i128) <= maks_r {
            self.emit(format!("{} = icmp uge {} {}, {}", lebar, rt, rv.text, bit));
        } else {
            self.emit(format!("{} = or i1 false, false", lebar));
        }
        // "128 atau lebih" cuma mungkin kalau tipe jumlahnya memuat 128 (`i8` tidak, `u8` ya).
        if maks_r >= 128 {
            self.emit(format!("{} = icmp {} {} {}, 128", besar, if rsigned { "sge" } else { "uge" }, rt, rv.text));
        } else {
            self.emit(format!("{} = or i1 false, false", besar));
        }
        let y = self.coerce_longgar(rv, &lv.ty);
        let mut buruk = self.fresh("gs.brk.");
        self.emit(format!("{} = or i1 {}, {}", buruk, neg, besar));
        // Jumlah yang sah tapi >= lebar: dijepit ke lebar-1, lalu hasilnya dibetulkan.
        let (jepit, mentah) = (self.fresh("gs.jpt."), self.fresh("gs.mth."));
        self.emit(format!("{} = select i1 {}, {} {}, {} {}", jepit, lebar, t, bit - 1, t, y.text));
        let instr = if ke_kiri { "shl" } else if signed { "ashr" } else { "lshr" };
        self.emit(format!("{} = {} {} {}, {}", mentah, instr, t, lv.text, jepit));
        // `i128` selebar acuan, dan acuan menggeser pola bitnya apa adanya (`3 << 127` = MIN): cuma jumlahnya diperiksa.
        if ke_kiri && lv.ty != JrgType::I128 {
            // Ke kiri sah cuma kalau tidak ada bit yang dibuang: digeser balik harus sama lagi.
            let (ada, luber, b2) = (self.fresh("gs.ada."), self.fresh("gs.lbh."), self.fresh("gs.brk."));
            self.emit(format!("{} = icmp ne {} {}, 0", ada, t, lv.text));
            self.emit(format!("{} = and i1 {}, {}", luber, lebar, ada));
            self.emit(format!("{} = or i1 {}, {}", b2, buruk, luber));
            let (balik, hilang, b3) = (self.fresh("gs.blk."), self.fresh("gs.hlg."), self.fresh("gs.brk."));
            self.emit(format!("{} = {} {} {}, {}", balik, if signed { "ashr" } else { "lshr" }, t, mentah, jepit));
            self.emit(format!("{} = icmp ne {} {}, {}", hilang, t, balik, lv.text));
            self.emit(format!("{} = or i1 {}, {}", b3, b2, hilang));
            buruk = b3;
        }
        let bad = self.fresh_label("geser.salah.");
        let ok = self.fresh_label("geser.ok.");
        self.terminate_unlikely_true(&buruk, &bad, &ok);
        self.start_block(bad);
        // Bit 1 `ke_kiri`: jumlahnya tak bertanda, jadi dicetak sebagai `u64`.
        let bendera = (if ke_kiri { 1 } else { 0 }) | (if rsigned || rbit > 64 { 0 } else { 2 });
        let lebar_bit = if signed { bit as i32 } else { -(bit as i32) };
        if bit > 64 || rbit > 64 {
            // Kiri atau jumlah 128 bit: keduanya dikirim utuh (dulu dipotong, `2^64` tertulis `0`).
            self.ensure_extern("declare void @jrg_panic_geser128(i64, i64, i64, i64, i32, i32) cold nounwind noreturn",
                "jrg_panic_geser128");
            let mut kata = Vec::new();
            for v in [lv, rv] {
                let w = if v.ty.int_bits().unwrap_or(64) > 64 { v.text.clone() } else {
                    let r = self.fresh("lbr.");
                    self.emit(format!("{} = {} {} {} to i128", r, if v.ty.is_signed_int() { "sext" } else { "zext" }, v.ty.llvm_ty(), v.text));
                    r
                };
                let (lo, sh, hi) = (self.fresh("lo."), self.fresh("sh."), self.fresh("hi."));
                self.emit(format!("{} = trunc i128 {} to i64", lo, w));
                self.emit(format!("{} = lshr i128 {}, 64", sh, w));
                self.emit(format!("{} = trunc i128 {} to i64", hi, sh));
                kata.push(format!("i64 {}, i64 {}", lo, hi));
            }
            self.emit(format!("call void @jrg_panic_geser128({}, {}, i32 {}, i32 {})", kata[0], kata[1], bendera & 1, lebar_bit));
        } else {
            let y64 = self.ke_i64_tampil(rv);
            self.ensure_extern(
                "declare void @jrg_panic_geser(i64, i64, i32, i32) cold nounwind noreturn",
                "jrg_panic_geser",
            );
            let x64 = self.ke_i64_tampil(lv);
            self.emit(format!("call void @jrg_panic_geser(i64 {}, i64 {}, i32 {}, i32 {})", x64, y64, bendera, lebar_bit));
        }
        self.terminate("unreachable".to_string());
        self.start_block(ok);
        // `ashr` yang dijepit sudah benar (semua bit jadi bit tanda); dua lainnya jadi nol.
        if !ke_kiri && signed { return Val { text: mentah, ty: lv.ty.clone() }; }
        let r = self.fresh("i.");
        self.emit(format!("{} = select i1 {}, {} 0, {} {}", r, lebar, t, t, mentah));
        Val { text: r, ty: lv.ty.clone() }
    }

    fn emit_div_zero_check(&mut self, lv: &Val, rv: &Val, sisa: bool) {
        let cmp = self.fresh("dzchk.");
        self.emit(format!("{} = icmp eq {} {}, 0", cmp, rv.ty.llvm_ty(), rv.text));
        let bad = self.fresh_label("divzero.");
        let ok = self.fresh_label("divok.");
        self.terminate_unlikely_true(&cmp, &bad, &ok);
        self.start_block(bad);
        self.ensure_extern(
            "declare void @jrg_panic_div_by_zero(i64, i32) cold nounwind noreturn",
            "jrg_panic_div_by_zero",
        );
        let kiri = self.ke_i64_tampil(lv);
        self.emit(format!("call void @jrg_panic_div_by_zero(i64 {}, i32 {})", kiri, if sisa { 1 } else { 0 }));
        self.terminate("unreachable".to_string());
        self.start_block(ok);
    }

    /// `x ** k` dengan `x` bulat dan `k` negatif tertulis: `pow` seperti `pangkat_bulat` acuan, jadi angkanya sama
    /// sampai bit terakhir.
    fn pangkat_pecahan(&mut self, lv: &Val, k: f64) -> Val {
        let x = self.coerce_longgar(lv, &JrgType::F64);
        let r = self.fresh("powi.");
        self.ensure_extern("declare double @llvm.pow.f64(double, double)", "llvm.pow.f64");
        self.emit(format!("{} = call double @llvm.pow.f64(double {}, double 0x{:016X})", r, x.text, k.to_bits()));
        Val { text: r, ty: JrgType::F64 }
    }

    /// `@jrg.ipow`: kuadrat-dan-kali di IR. Luapan di sini berarti hasil sebenarnya tidak muat 64 bit (tiap hasil antara
    /// tidak lebih besar dari hasil akhir), jadi jalur gagal — juga eksponen negatif — menyerahkan ke `jrg_ipow_i64`,
    /// yang menghitung ulang lalu berhenti dengan kalimatnya sendiri; situsnya dipasang di jalur itu saja.
    fn pastikan_ipow(&mut self) {
        if !self.declared_externs.insert("jrg.ipow".to_string()) { return; }
        self.ensure_extern("declare i64 @jrg_ipow_i64(i64, i64)", "jrg_ipow_i64");
        self.ensure_extern("declare {i64, i1} @llvm.smul.with.overflow.i64(i64, i64)", "llvm.smul.with.overflow.i64");
        self.tambah_definisi("define internal i64 @jrg.ipow(i64 %b, i64 %e, i32 %s) nounwind {\n\
entry:\n  %neg = icmp slt i64 %e, 0\n  br i1 %neg, label %gagal, label %kepala\n\
kepala:\n  %acc = phi i64 [1, %entry], [%acc1, %kuadrat]\n  %x = phi i64 [%b, %entry], [%x2, %kuadrat]\n\
  %k = phi i64 [%e, %entry], [%k1, %kuadrat]\n  %ganjil = trunc i64 %k to i1\n  br i1 %ganjil, label %kali, label %geser\n\
kali:\n  %m = call {i64, i1} @llvm.smul.with.overflow.i64(i64 %acc, i64 %x)\n  %mv = extractvalue {i64, i1} %m, 0\n\
  %mo = extractvalue {i64, i1} %m, 1\n  br i1 %mo, label %gagal, label %geser, !prof !0\n\
geser:\n  %acc1 = phi i64 [%acc, %kepala], [%mv, %kali]\n  %k1 = lshr i64 %k, 1\n  %habis = icmp eq i64 %k1, 0\n\
  br i1 %habis, label %selesai, label %kuadrat\n\
kuadrat:\n  %q = call {i64, i1} @llvm.smul.with.overflow.i64(i64 %x, i64 %x)\n  %x2 = extractvalue {i64, i1} %q, 0\n\
  %qo = extractvalue {i64, i1} %q, 1\n  br i1 %qo, label %gagal, label %kepala, !prof !0\n\
selesai:\n  ret i64 %acc1\n\
gagal:\n  %pasang = icmp sge i32 %s, 0\n  br i1 %pasang, label %situs, label %runtime\n\
situs:\n  store i32 %s, ptr @jrg_situs\n  br label %runtime\n\
runtime:\n  %r = call i64 @jrg_ipow_i64(i64 %b, i64 %e) cold\n  ret i64 %r\n}\n".to_string());
    }

    /// `@jrg.ipow` untuk alas `u64`: dikali tak bertanda, jadi hasil 2^63..2^64-1 (`(2 as uint) ** 63`) sah; dulu lewat
    /// `ipow` bertanda dan ditolak "tidak muat di 64 bit bertanda".
    fn pastikan_upow(&mut self) {
        if !self.declared_externs.insert("jrg.upow".to_string()) { return; }
        self.ensure_extern("declare i64 @jrg_upow_u64(i64, i64)", "jrg_upow_u64");
        self.ensure_extern("declare {i64, i1} @llvm.umul.with.overflow.i64(i64, i64)", "llvm.umul.with.overflow.i64");
        self.tambah_definisi("define internal i64 @jrg.upow(i64 %b, i64 %e, i32 %s) nounwind {\n\
entry:\n  %neg = icmp slt i64 %e, 0\n  br i1 %neg, label %gagal, label %kepala\n\
kepala:\n  %acc = phi i64 [1, %entry], [%acc1, %kuadrat]\n  %x = phi i64 [%b, %entry], [%x2, %kuadrat]\n\
  %k = phi i64 [%e, %entry], [%k1, %kuadrat]\n  %ganjil = trunc i64 %k to i1\n  br i1 %ganjil, label %kali, label %geser\n\
kali:\n  %m = call {i64, i1} @llvm.umul.with.overflow.i64(i64 %acc, i64 %x)\n  %mv = extractvalue {i64, i1} %m, 0\n\
  %mo = extractvalue {i64, i1} %m, 1\n  br i1 %mo, label %gagal, label %geser, !prof !0\n\
geser:\n  %acc1 = phi i64 [%acc, %kepala], [%mv, %kali]\n  %k1 = lshr i64 %k, 1\n  %habis = icmp eq i64 %k1, 0\n\
  br i1 %habis, label %selesai, label %kuadrat\n\
kuadrat:\n  %q = call {i64, i1} @llvm.umul.with.overflow.i64(i64 %x, i64 %x)\n  %x2 = extractvalue {i64, i1} %q, 0\n\
  %qo = extractvalue {i64, i1} %q, 1\n  br i1 %qo, label %gagal, label %kepala, !prof !0\n\
selesai:\n  ret i64 %acc1\n\
gagal:\n  %pasang = icmp sge i32 %s, 0\n  br i1 %pasang, label %situs, label %runtime\n\
situs:\n  store i32 %s, ptr @jrg_situs\n  br label %runtime\n\
runtime:\n  %r = call i64 @jrg_upow_u64(i64 %b, i64 %e) cold\n  ret i64 %r\n}\n".to_string());
    }

    pub fn pow_binop(&mut self, lv: &Val, rv: &Val, span: Span) -> Result<Val, String> {
        if lv.ty == JrgType::Any || rv.ty == JrgType::Any {
            return self.arith_any(&BinaryOp::Pow, lv, rv, span);
        }
        if lv.ty.is_float() || rv.ty.is_float() {
            self.ensure_extern(
                "declare double @llvm.pow.f64(double, double)",
                "llvm.pow.f64",
            );
            let lv64 = self.coerce_longgar(lv, &JrgType::F64);
            let rv64 = self.coerce_longgar(rv, &JrgType::F64);
            let r = self.fresh("pow.");
            self.emit(format!(
                "{} = call{} double @llvm.pow.f64(double {}, double {})",
                r,
                self.fast_math_flag(),
                lv64.text,
                rv64.text
            ));
            let out = Val { text: r, ty: JrgType::F64 };
            return Ok(if lv.ty.is_float() { self.coerce_longgar(&out, &lv.ty) } else { out });
        }
        if lv.ty == JrgType::U64 && rv.ty.is_int() {
            self.pastikan_upow();
            let r64 = self.ke_i64_terperiksa(rv, "**");
            let r = self.fresh("upow.");
            let situs = self.situs_untuk_runtime();
            self.emit(format!("{} = call i64 @jrg.upow(i64 {}, i64 {}, i32 {})", r, lv.text, r64.text, situs));
            return Ok(Val { text: r, ty: JrgType::U64 });
        }
        if lv.ty == JrgType::I128 && rv.ty.is_int() {
            // `i128 ** n` di 128 bit (dulu alasnya dipotong ke 64 bit, `3 ** 70` ditolak).
            self.ensure_extern("declare void @jrg_ipow_i128(i64, i64, i64, ptr)", "jrg_ipow_i128");
            let r64 = self.ke_i64_terperiksa(rv, "**");
            let (lo, sh, hi) = (self.fresh("lo."), self.fresh("sh."), self.fresh("hi."));
            self.emit(format!("{} = trunc i128 {} to i64", lo, lv.text));
            self.emit(format!("{} = lshr i128 {}, 64", sh, lv.text));
            self.emit(format!("{} = trunc i128 {} to i64", hi, sh));
            let keluar = self.alloca_raw("ipw128.", "i128", Some(16));
            self.emit(format!("call void @jrg_ipow_i128(i64 {}, i64 {}, i64 {}, ptr {})", lo, hi, r64.text, keluar));
            return Ok(self.load_place(&keluar, &JrgType::I128));
        }
        if lv.ty.is_int() && lv.ty.int_bits().map_or(false, |b| b < 64) {
            // Tipe sempit (Fase 8c): dihitung di 128 bit, jadi luapan di atas 64 bit tetap menyebut lebar tipenya.
            self.ensure_extern("declare void @jrg_ipow_i128(i64, i64, i64, ptr)", "jrg_ipow_i128");
            let l64 = self.coerce_longgar(lv, &JrgType::lebar_mesin());
            let r64 = self.ke_i64_terperiksa(rv, "**");
            let hi = self.fresh("hi.");
            self.emit(format!("{} = ashr i64 {}, 63", hi, l64.text));
            let keluar = self.alloca_raw("ipw128.", "i128", Some(16));
            self.emit(format!("call void @jrg_ipow_i128(i64 {}, i64 {}, i64 {}, ptr {})", l64.text, hi, r64.text, keluar));
            let out = self.load_place(&keluar, &JrgType::I128);
            let (lo, hi) = super::codegen_konversi::jangkauan(&lv.ty);
            let (a, b, c) = (self.fresh("ipw."), self.fresh("ipw."), self.fresh("ipw."));
            self.emit(format!("{} = icmp slt i128 {}, {}", a, out.text, lo));
            self.emit(format!("{} = icmp sgt i128 {}, {}", b, out.text, hi));
            self.emit(format!("{} = or i1 {}, {}", c, a, b));
            let (bit, bertanda) = (lv.ty.int_bits().unwrap_or(64), lv.ty.is_signed_int() as i32);
            let (l, r) = (l64.text.clone(), r64.text.clone());
            self.gagal_bila(&c, |cg| {
                cg.ensure_extern("declare void @jrg_panic_luber(i64, i64, i32, i32, i32) cold nounwind noreturn", "jrg_panic_luber");
                cg.emit(format!("call void @jrg_panic_luber(i64 {}, i64 {}, i32 6, i32 {}, i32 {})", l, r, bit, bertanda));
                cg.terminate("unreachable".to_string());
            });
            let t = self.fresh("ipw.");
            self.emit(format!("{} = trunc i128 {} to {}", t, out.text, lv.ty.llvm_ty()));
            return Ok(Val { text: t, ty: lv.ty.clone() });
        }
        if lv.ty.is_int() {
            self.pastikan_ipow();
            // Operand di luar 64 bit dan hasil yang tidak muat di tipe kirinya ditolak, bukan dipotong (AGI-20261119-49).
            let l64 = self.ke_i64_terperiksa(lv, "**");
            let r64 = self.ke_i64_terperiksa(rv, "**");
            let r = self.fresh("ipow.");
            let situs = self.situs_untuk_runtime();
            self.emit(format!("{} = call i64 @jrg.ipow(i64 {}, i64 {}, i32 {})", r, l64.text, r64.text, situs));
            let out = Val { text: r, ty: JrgType::lebar_mesin() };
            if !matches!(lv.ty, JrgType::I64 | JrgType::I128 | JrgType::U128) {
                let (lo, hi) = super::codegen_konversi::jangkauan(&lv.ty);
                let (a, b, c) = (self.fresh("ipw."), self.fresh("ipw."), self.fresh("ipw."));
                self.emit(format!("{} = icmp slt i64 {}, {}", a, out.text, lo.max(i64::MIN as i128)));
                self.emit(format!("{} = icmp sgt i64 {}, {}", b, out.text, hi.min(i64::MAX as i128)));
                self.emit(format!("{} = or i1 {}, {}", c, a, b));
                // Kalimat luapan bersama `+ - * /`, dengan kedua operannya (dulu cuma hasilnya).
                let (bit, bertanda) = (lv.ty.int_bits().unwrap_or(64), lv.ty.is_signed_int() as i32);
                let (l, r) = (l64.text.clone(), r64.text.clone());
                self.gagal_bila(&c, |cg| {
                    cg.ensure_extern("declare void @jrg_panic_luber(i64, i64, i32, i32, i32) cold nounwind noreturn", "jrg_panic_luber");
                    cg.emit(format!("call void @jrg_panic_luber(i64 {}, i64 {}, i32 6, i32 {}, i32 {})", l, r, bit, bertanda));
                    cg.terminate("unreachable".to_string());
                });
            }
            return Ok(self.coerce_longgar(&out, &lv.ty));
        }
        Err(format!("operator `**` tidak berlaku untuk tipe `{}`", lv.ty))
    }

    /// Bulat beda lebar (`int_bersama`), atau pecahan beda lebar: yang lebih lebar (`f32` < `float` < `f128`), seperti
    /// operator banding atas dua pecahan telanjang. Tuple: per elemen.
    pub(crate) fn lebar_bersama(a: &JrgType, b: &JrgType) -> Option<JrgType> {
        let pecah = |t: &JrgType| match t { JrgType::F32 => Some(0), JrgType::F128 => Some(2), t if t.is_float() => Some(1), _ => None };
        if let JrgType::Tuple(xs) = a {
            let JrgType::Tuple(ys) = b else { return None };
            if a == b || xs.len() != ys.len() { return None; }
            let isi: Option<Vec<_>> = xs.iter().zip(ys).map(|(x, y)| if x == y { Some(x.clone()) } else { Self::lebar_bersama(x, y) }).collect();
            return isi.map(JrgType::Tuple);
        }
        match (pecah(a), pecah(b)) {
            (Some(i), Some(j)) if i != j => Some(if i > j { a.clone() } else { b.clone() }),
            _ => Self::int_bersama(a, b),
        }
    }

    /// Tuple dilebarkan per elemen ke `ke` (tipe dari `lebar_bersama`).
    fn lebarkan_tuple(&mut self, v: &Val, ke: &JrgType) -> Val {
        let (JrgType::Tuple(xs), JrgType::Tuple(ys)) = (&v.ty, ke) else { return v.clone() };
        let mut acc = "undef".to_string();
        for (i, (x, y)) in xs.clone().iter().zip(ys.clone().iter()).enumerate() {
            let e = self.fresh("lbt.");
            self.emit(format!("{} = extractvalue {} {}, {}", e, v.ty.llvm_ty(), v.text, i));
            let ev = Val { text: e, ty: x.clone() };
            let k = if x == y { ev } else if matches!(y, JrgType::Tuple(_)) { self.lebarkan_tuple(&ev, y) } else { self.coerce_longgar(&ev, y) };
            let n = self.fresh("lbt.");
            self.emit(format!("{} = insertvalue {} {}, {} {}, {}", n, ke.llvm_ty(), acc, y.llvm_ty(), k.text, i));
            acc = n;
        }
        Val { text: acc, ty: ke.clone() }
    }

    /// Tipe bulat terkecil yang memuat semua nilai `a` dan `b` yang BERBEDA tipe; `None`
    /// kalau sama, bukan bilangan bulat, atau butuh lebih dari 128 bit.
    pub(crate) fn int_bersama(a: &JrgType, b: &JrgType) -> Option<JrgType> {
        if a == b || !a.is_int() || !b.is_int() { return None; }
        let (ba, bb) = (a.int_bits()?, b.int_bits()?);
        if a.is_signed_int() == b.is_signed_int() {
            return Some(if ba >= bb { a.clone() } else { b.clone() });
        }
        let (bt, btt) = if a.is_signed_int() { (ba, bb) } else { (bb, ba) };
        Some(match bt.max(btt * 2) {
            8 => JrgType::I8, 16 => JrgType::I16, 32 => JrgType::I32,
            64 => JrgType::I64, 128 => JrgType::I128, _ => return None,
        })
    }

    pub fn cmp_binop_pub_entry(&mut self, op: &BinaryOp, lv: &Val, rv: &Val, span: Span) -> Result<Val, String> {
        self.cmp_binop(op, lv, rv, span)
    }

    fn cmp_binop(&mut self, op: &BinaryOp, lv: &Val, rv: &Val, _span: Span) -> Result<Val, String> {
        if lv.ty == JrgType::Str {
            return self.str_cmp(op, lv, rv);
        }
        if lv.ty.is_float() {
            let pred = match op {
                BinaryOp::Eq => "oeq", BinaryOp::Ne => "une", BinaryOp::Lt => "olt",
                BinaryOp::Le => "ole", BinaryOp::Gt => "ogt", BinaryOp::Ge => "oge",
                _ => unreachable!(),
            };
            let r = self.fresh("fc.");
            self.emit(format!(
                "{} = fcmp{} {} {} {}, {}",
                r,
                self.fast_math_flag(),
                pred,
                lv.ty.llvm_ty(),
                lv.text,
                rv.text
            ));
            return Ok(self.from_i1(&r));
        }
        if lv.ty == JrgType::Bool {
            let pred = match op { BinaryOp::Eq => "eq", BinaryOp::Ne => "ne", _ => return Err("bool hanya mendukung `==`/`!=`".into()) };
            let r = self.fresh("bc.");
            self.emit(format!("{} = icmp {} i8 {}, {}", r, pred, lv.text, rv.text));
            return Ok(self.from_i1(&r));
        }
        // `rune` ikut jalur ini: perbandingan codepoint, tak bertanda.
        // Diukur: `'a' < 'b'` bernilai true, `'a' == 'a'` true.
        if lv.ty.berbasis_int() {
            let signed = lv.ty.is_signed_int();
            let pred = match (op, signed) {
                (BinaryOp::Eq, _) => "eq", (BinaryOp::Ne, _) => "ne",
                (BinaryOp::Lt, true) => "slt", (BinaryOp::Lt, false) => "ult",
                (BinaryOp::Le, true) => "sle", (BinaryOp::Le, false) => "ule",
                (BinaryOp::Gt, true) => "sgt", (BinaryOp::Gt, false) => "ugt",
                (BinaryOp::Ge, true) => "sge", (BinaryOp::Ge, false) => "uge",
                _ => unreachable!(),
            };
            let r = self.fresh("ic.");
            self.emit(format!("{} = icmp {} {} {}, {}", r, pred, lv.ty.llvm_ty(), lv.text, rv.text));
            return Ok(self.from_i1(&r));
        }
        // Pegangan (`Atomic`, `Mutex`, channel) sama kalau menunjuk keadaan yang sama; pointer mentah kalau alamatnya sama.
        if matches!(lv.ty, JrgType::Sinkron(_) | JrgType::Chan(_) | JrgType::Alamat) {
            let pred = match op {
                BinaryOp::Eq => "eq", BinaryOp::Ne => "ne",
                _ => return Err(super::galat::tandai(_span, crate::interpreter::pesan_banding(
                    &lv.ty.nama_typeof(), &rv.ty.nama_typeof()))),
            };
            let r = self.fresh("pc.");
            self.emit(format!("{} = icmp {} {} {}, {}", r, pred, lv.ty.llvm_ty(), lv.text, rv.text));
            return Ok(self.from_i1(&r));
        }
        if Self::butuh_eq_struktural(&lv.ty) {
            // Agregat dibandingkan komponen demi komponen — lihat
            // `codegen_eq.rs`. Ditaruh di ujung, sesudah semua tipe skalar,
            // supaya jalur terpanas (`icmp` int) tidak kena cabang tambahan.
            return self.agregat_cmp(op, lv, rv, _span);
        }
        // Dua nilai yang bisa dipanggil: gagal SAAT JALAN dengan kalimat acuan — `arr::unique([f])` tidak pernah
        // membandingkan apa pun dan menjawab `[<closure>]`; dulu instans lapisnya ditolak saat kompilasi.
        if matches!(lv.ty, JrgType::Fn(..)) && matches!(rv.ty, JrgType::Fn(..)) {
            // Nama tiap sisi dari nilainya, seperti `typeof`: lingkungan `null` = `function`, selain itu `closure`.
            let null = |cg: &mut Self, v: &Val| {
                let (e, n) = (cg.fresh("bfe."), cg.fresh("bfn."));
                cg.emit(format!("{} = extractvalue %JrgFn {}, 1", e, v.text));
                cg.emit(format!("{} = icmp eq ptr {}, null", n, e));
                n
            };
            let (ln, rn) = (null(self, &lv), null(self, &rv));
            let mut pilihan = Vec::new();
            for ki in ["function", "closure"] {
                for ka in ["function", "closure"] {
                    let p = self.intern_string(&crate::interpreter::pesan_banding(ki, ka));
                    pilihan.push(self.split_str(&p));
                }
            }
            let pilih = |cg: &mut Self, ty: &str, ambil: &dyn Fn(&(String, String)) -> String| {
                let (ff, fc, cf, cc) = (ambil(&pilihan[0]), ambil(&pilihan[1]), ambil(&pilihan[2]), ambil(&pilihan[3]));
                let (f, c, h) = (cg.fresh("bfs."), cg.fresh("bfs."), cg.fresh("bfs."));
                cg.emit(format!("{} = select i1 {}, {} {}, {} {}", f, rn, ty, ff, ty, fc));
                cg.emit(format!("{} = select i1 {}, {} {}, {} {}", c, rn, ty, cf, ty, cc));
                cg.emit(format!("{} = select i1 {}, {} {}, {} {}", h, ln, ty, f, ty, c));
                h
            };
            let mp = pilih(self, "ptr", &|x| x.0.clone());
            let ml = pilih(self, "i64", &|x| x.1.clone());
            self.ensure_extern("declare void @jrg_panic(ptr, i64) cold nounwind noreturn", "jrg_panic");
            self.emit(format!("call void @jrg_panic(ptr {}, i64 {})", mp, ml));
            self.terminate("unreachable".to_string());
            let mati = self.fresh_label("bk.fn.");
            self.start_block(mati);
            return Ok(self.from_i1("false"));
        }
        // `{:?}` di sini dulu mencetak NAMA VARIAN Rust (`Eq`) kepada orang
        // yang menulis `==` — kelas Fase EJAAN, di pintu yang belum tersapu.
        Err(format!("perbandingan `{}` tidak didukung untuk tipe `{}`",
                    crate::interpreter::operator::simbol_biner(op), lv.ty))
    }

    /// Ubah sebuah nilai jadi `string` untuk keperluan konkatenasi.
    fn jadikan_string(&mut self, v: &Val, span: Span) -> Result<Val, String> {
        if v.ty == JrgType::Str { return Ok(v.clone()); }
        // Agregat dan tipe pemakai lewat pintu TAMPILAN (hook `to_string` ikut), seperti `wok`.
        if matches!(v.ty, JrgType::Struct(_) | JrgType::Enum(_) | JrgType::Array(..)
            | JrgType::Slice(_) | JrgType::Tuple(_) | JrgType::Dict(_) | JrgType::DictCampur(_)) {
            return self.build_display_str(v);
        }
        self.do_cast(v, &JrgType::Str, span)
    }

    /// `str * n` — pengulangan string; negatif dan hasil kegedean ditolak runtime dengan kalimat acuan.
    pub(crate) fn ulang_string(&mut self, sv: &Val, nv: &Val) -> Result<Val, String> {
        self.ensure_extern(
            "declare void @jrg_str_repeat(ptr, i64, i64, ptr, ptr)", "jrg_str_repeat");
        // Pengali di luar 64 bit dijenuhkan, bukan dipotong: `2^64` dulu jadi 0 dan menjawab "" (AGI-20261119-49);
        // yang jenuh ditolak runtime dengan kalimat batas ukurannya.
        let n64 = self.jenuh_i64(nv);
        let (sptr, slen) = self.split_str(sv);
        let outp = self.alloca_raw("rpp.", "ptr", None);
        let outl = self.alloca_raw("rpl.", "i64", None);
        self.emit(format!(
            "call void @jrg_str_repeat(ptr {}, i64 {}, i64 {}, ptr {}, ptr {})",
            sptr, slen, n64.text, outp, outl));
        self.join_str(&outp, &outl)
    }

    /// `[a..] + [b..]` — array baru berisi keduanya, berurutan.
    fn sambung_array(&mut self, lv: &Val, rv: &Val, elem: &JrgType, ln: u64, rn: u64) -> Result<Val, String> {
        let hasil_ty = JrgType::Array(Box::new(elem.clone()), ln + rn);
        let slot = self.alloca_typed("cat.", &hasil_ty);

        let lsrc = self.spill_to_place(lv);
        let rsrc = self.spill_to_place(rv);
        let ukuran_elem = self.types.sizeof(elem);

        self.ensure_extern(
            "declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)",
            "llvm.memcpy.p0.p0.i64",
        );
        // Sisi kiri ditulis di awal.
        self.emit(format!(
            "call void @llvm.memcpy.p0.p0.i64(ptr {}, ptr {}, i64 {}, i1 false)",
            slot, lsrc, ukuran_elem * ln
        ));
        // Sisi kanan tepat sesudahnya.
        let ofs = self.fresh("catr.");
        self.emit(format!(
            "{} = getelementptr {}, ptr {}, i64 0, i64 {}",
            ofs, hasil_ty.llvm_ty(), slot, ln
        ));
        self.emit(format!(
            "call void @llvm.memcpy.p0.p0.i64(ptr {}, ptr {}, i64 {}, i1 false)",
            ofs, rsrc, ukuran_elem * rn
        ));
        Ok(self.load_place(&slot, &hasil_ty))
    }

    /// Sambung dua koleksi ketika panjang hasilnya baru diketahui saat jalan.
    pub(crate) fn sambung_slice(&mut self, lv: &Val, rv: &Val, elem: &JrgType, span: Span)
        -> Result<Val, String>
    {
        let _ = span;
        let ukuran = self.types.sizeof(elem);
        let align = self.types.alignof(elem);
        self.ensure_extern("declare ptr @jrg_alloc(i64, i64)", "jrg_alloc");
        self.ensure_extern(
            "declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)",
            "llvm.memcpy.p0.p0.i64");

        let (lp, ln) = self.bagian_koleksi_impl(lv, elem);
        let (rp, rn) = self.bagian_koleksi_impl(rv, elem);

        let total = self.fresh("ctn.");
        self.emit(format!("{} = add i64 {}, {}", total, ln, rn));
        let byte = self.fresh("ctb.");
        self.emit(format!("{} = mul i64 {}, {}", byte, total, ukuran));
        let buf = self.fresh("ctp.");
        self.emit(format!("{} = call ptr @jrg_alloc(i64 {}, i64 {})", buf, byte, align));

        let lbyte = self.fresh("ctlb.");
        self.emit(format!("{} = mul i64 {}, {}", lbyte, ln, ukuran));
        self.emit(format!(
            "call void @llvm.memcpy.p0.p0.i64(ptr {}, ptr {}, i64 {}, i1 false)",
            buf, lp, lbyte));
        let ujung = self.fresh("ctu.");
        self.emit(format!("{} = getelementptr i8, ptr {}, i64 {}", ujung, buf, lbyte));
        let rbyte = self.fresh("ctrb.");
        self.emit(format!("{} = mul i64 {}, {}", rbyte, rn, ukuran));
        self.emit(format!(
            "call void @llvm.memcpy.p0.p0.i64(ptr {}, ptr {}, i64 {}, i1 false)",
            ujung, rp, rbyte));

        let s1 = self.fresh("ctv.");
        self.emit(format!("{} = insertvalue %JrgSlice undef, ptr {}, 0", s1, buf));
        let s2 = self.fresh("ctv.");
        self.emit(format!("{} = insertvalue %JrgSlice {}, i64 {}, 1", s2, s1, total));
        Ok(Val { text: s2, ty: JrgType::Slice(Box::new(elem.clone())) })
    }

    /// (penunjuk data, panjang) dari sebuah array tetap atau slice.
    pub(crate) fn bagian_koleksi_impl(&mut self, v: &Val, _elem: &JrgType) -> (String, String) {
        match &v.ty {
            JrgType::Slice(_) => {
                let p = self.fresh("bkp.");
                self.emit(format!("{} = extractvalue %JrgSlice {}, 0", p, v.text));
                let n = self.fresh("bkn.");
                self.emit(format!("{} = extractvalue %JrgSlice {}, 1", n, v.text));
                (p, n)
            }
            JrgType::Array(_, n) => {
                let slot = self.spill_to_place(v);
                let p = self.fresh("bkp.");
                self.emit(format!("{} = getelementptr {}, ptr {}, i64 0, i64 0",
                                  p, v.ty.llvm_ty(), slot));
                (p, n.to_string())
            }
            _ => (v.text.clone(), "0".to_string()),
        }
    }

    /// Template literal `«teks ${ekspresi} teks»`.
    fn codegen_template(&mut self, parts: &[TemplatePart], span: Span) -> Result<Val, String> {
        let mut hasil: Option<Val> = None;
        for part in parts {
            let potongan = match part {
                TemplatePart::Text(t) => self.intern_string(t),
                TemplatePart::Expr(e) => {
                    let v = self.codegen_expr(e, None)?;
                    self.val_to_str(&v)?
                }
            };
            hasil = Some(match hasil {
                None => potongan,
                Some(a) => self.str_concat(&a, &potongan)?,
            });
        }
        let _ = span;
        Ok(hasil.unwrap_or_else(|| self.intern_string("")))
    }

    /// Jadikan sebuah nilai MILIK SENDIRI sebelum ia diikat ke nama baru.
    pub fn ambil_milik(&mut self, e: &Expr, v: Val) -> Result<Val, String> {
        // Bukan cuma tipe yang SENDIRI sebuah penunjuk: sebuah struct berisi slice
        // juga harus disalin, dan versi pertama pemeriksaan ini cuma melihat lapis …
        if !Self::punya_penunjuk(&v.ty) && !self.isi_dalam_perlu_salin(&v.ty) {
            return Ok(v);
        }
        // Nilai yang baru dibuat memang segar DI TINGKAT LUARNYA, tapi tidak
        // otomatis di dalamnya: `Kotak { isi: s }` adalah struct baru yang memuat …
        if Self::pasti_segar(e) && !self.isi_dalam_perlu_salin(&v.ty) && !self.hasil_menumpang(e) {
            return Ok(v);
        }
        Ok(self.salin_dalam(&v))
    }

    /// Apakah tipe ini SENDIRI sebuah penunjuk ke buffer yang bisa dibagi?
    pub fn punya_penunjuk(t: &JrgType) -> bool {
        matches!(t, JrgType::Slice(_) | JrgType::Dict(_))
    }

    /// Apakah ada penunjuk semacam itu DI DALAMNYA?
    pub fn isi_dalam_perlu_salin(&self, t: &JrgType) -> bool {
        match t {
            JrgType::Slice(e) | JrgType::Dict(e) => self.butuh_salin(e),
            JrgType::Array(e, n) => *n > 0 && self.butuh_salin(e),
            _ => self.butuh_salin(t),
        }
    }

    /// `==`/`!=` dua nilai dari golongan BERBEDA: tidak pernah sama, seperti di dua mesin lain.
    pub(crate) fn banding_beda_golongan(op: &BinaryOp, l: &JrgType, r: &JrgType) -> Option<Val> {
        if !matches!(op, BinaryOp::Eq | BinaryOp::Ne) { return None; }
        let golongan = |t: &JrgType| match t {
            JrgType::Str => Some(0),
            JrgType::Rune => Some(1),
            JrgType::Bool => Some(2),
            t if t.is_int() || t.is_float() => Some(3),
            JrgType::Sinkron(k) => Some(4 + *k as i32),
            JrgType::Chan(_) => Some(6),
            JrgType::Array(_, _) | JrgType::Slice(_) => Some(7),
            JrgType::Tuple(_) => Some(8),
            JrgType::Struct(_) => Some(9),
            JrgType::Enum(_) => Some(10),
            JrgType::Dict(_) | JrgType::DictCampur(_) => Some(11),
            JrgType::Fn(..) => Some(12),
            JrgType::Masa(..) => Some(13),
            JrgType::Alamat => Some(14),
            _ => None,
        };
        let (a, b) = (golongan(l)?, golongan(r)?);
        // Dua struct BERLAINAN tipe (bukan instans generik yang sama) tidak pernah sama di acuan, juga induk lawan
        // turunannya; dulu ditolak saat kompilasi (temuan Yoga). `eq` milik pemakai sudah dicoba sebelum ini.
        let beda_struct = matches!((l, r), (JrgType::Struct(x), JrgType::Struct(y))
            if super::generik::dasar(x) != super::generik::dasar(y));
        if a == b && !beda_struct { return None; }
        Some(Val { text: if matches!(op, BinaryOp::Ne) { "1" } else { "0" }.to_string(), ty: JrgType::Bool })
    }

    /// Apakah nilai bertipe ini memegang penyangga yang bisa terbagi — menembus tuple,
    /// struct (termasuk yang bersarang) dan payload enum (`Option<[]int>`).
    pub fn butuh_salin(&self, t: &JrgType) -> bool {
        self.butuh_salin_dalam(t, 0)
    }

    fn butuh_salin_dalam(&self, t: &JrgType, dalam: u8) -> bool {
        if dalam > 12 { return false; }
        match t {
            JrgType::Slice(_) | JrgType::Dict(_) | JrgType::DictCampur(_) | JrgType::Any | JrgType::Kotak(_) => true,
            JrgType::Array(e, n) => *n > 0 && self.butuh_salin_dalam(e, dalam + 1),
            JrgType::Tuple(ts) => ts.iter().any(|x| self.butuh_salin_dalam(x, dalam + 1)),
            JrgType::Struct(nama) => self.types.structs.get(nama)
                .map_or(false, |l| l.fields.iter().any(|f| self.butuh_salin_dalam(&f.1, dalam + 1))),
            JrgType::Enum(nama) => self.types.enums.get(nama)
                .map_or(false, |l| l.variants.iter().any(|v|
                    v.payload.field_types().iter().any(|x| self.butuh_salin_dalam(x, dalam + 1)))),
            _ => false,
        }
    }

    pub fn isi_perlu_salin(t: &JrgType) -> bool {
        match t {
            JrgType::Slice(_) | JrgType::Dict(_) => true,
            JrgType::Array(e, n) => *n > 0 && Self::isi_perlu_salin(e),
            JrgType::Tuple(ts) => ts.iter().any(Self::isi_perlu_salin),
            _ => false,
        }
    }

    /// Salin sebuah nilai sampai ke dalam, sehingga hasilnya tidak berbagi satu
    /// buffer pun dengan aslinya.
    pub fn salin_dalam(&mut self, v: &Val) -> Val {
        if self.butuh_salin(&v.ty) && self.lewat_bantu(&v.ty) { return self.salin_lewat_bantu(v); }
        match &v.ty {
            JrgType::Dict(_) | JrgType::DictCampur(_) => {
                // Nilai di dalam dict ikut, lewat jalur yang sama.
                self.salin_dict(v)
            }
            // Kotak: array/dict di dalamnya baru diketahui saat jalan, jadi disalin primitif C.
            JrgType::Any => {
                let tempat = self.spill_to_place(v);
                self.ensure_extern("declare void @jrg_any_salin(ptr)", "jrg_any_salin");
                self.emit(format!("call void @jrg_any_salin(ptr {})", tempat));
                self.load_place(&tempat, &JrgType::Any)
            }
            JrgType::Slice(e) => {
                let luar = self.salin_slice(v);
                if !self.butuh_salin(e) { return luar; }
                let e = (**e).clone();
                let (data, n) = self.bagian_slice(&luar);
                let _ = self.salin_tiap(&data, &n, &e);
                luar
            }
            JrgType::Array(e, n) if *n > 0 && self.butuh_salin(e) => {
                let e = (**e).clone();
                let tempat = self.spill_to_place(v);
                let p = self.fresh("sdp.");
                self.emit(format!("{} = getelementptr {}, ptr {}, i64 0, i64 0",
                    p, v.ty.llvm_ty(), tempat));
                self.salin_tiap(&p, &n.to_string(), &e);
                self.load_place(&tempat, &v.ty)
            }
            JrgType::Tuple(ts) if self.butuh_salin(&v.ty) => {
                let ts = ts.clone();
                let tempat = self.spill_to_place(v);
                for (i, t) in ts.iter().enumerate() {
                    if !self.butuh_salin(t) { continue; }
                    let fp = self.fresh("sdt.");
                    self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 {}",
                        fp, v.ty.llvm_ty(), tempat, i));
                    self.salin_field_di_tempat(&fp, t);
                }
                self.load_place(&tempat, &v.ty)
            }
            JrgType::Struct(nama) => {
                let Some(layout) = self.types.structs.get(nama).cloned() else { return v.clone() };
                if !self.butuh_salin(&v.ty) {
                    return v.clone();
                }
                let tempat = self.spill_to_place(v);
                for (i, f) in layout.fields.iter().enumerate() {
                    if !self.butuh_salin(&f.1) { continue; }
                    let fp = self.fresh("sds.");
                    self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 {}",
                        fp, v.ty.llvm_ty(), tempat, i));
                    self.salin_field_di_tempat(&fp, &f.1);
                }
                self.load_place(&tempat, &v.ty)
            }
            // Enum: cuma payload varian yang SEDANG dipegang yang disalin, dipilih dari tagnya.
            JrgType::Enum(nama) if self.butuh_salin(&v.ty) => {
                let Some(layout) = self.types.enums.get(nama).cloned() else { return v.clone() };
                let tempat = self.spill_to_place(v);
                let tp = self.fresh("sde.");
                self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 0", tp, v.ty.llvm_ty(), tempat));
                let tag = self.fresh("sdet.");
                self.emit(format!("{} = load i32, ptr {}", tag, tp));
                let perlu: Vec<_> = layout.variants.iter()
                    .filter(|x| x.payload.field_types().iter().any(|t| self.butuh_salin(t))).cloned().collect();
                let usai = self.fresh_label("sde.usai.");
                let label: Vec<String> = perlu.iter().map(|_| self.fresh_label("sde.var.")).collect();
                let kasus: Vec<String> = perlu.iter().zip(&label)
                    .map(|(x, l)| format!("i32 {}, label %{}", x.tag, l)).collect();
                self.terminate(format!("switch i32 {}, label %{} [ {} ]", tag, usai, kasus.join(" ")));
                for (x, l) in perlu.iter().zip(&label) {
                    self.start_block(l.clone());
                    let ps = x.payload.as_llvm_struct();
                    let blob = self.fresh("sdeb.");
                    self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 1", blob, v.ty.llvm_ty(), tempat));
                    for (i, t) in x.payload.field_types().iter().enumerate() {
                        if !self.butuh_salin(t) { continue; }
                        let fp = self.fresh("sdef.");
                        self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 {}", fp, ps, blob, i));
                        self.salin_field_di_tempat(&fp, t);
                    }
                    if !self.is_terminated() { self.terminate(format!("br label %{}", usai)); }
                }
                self.start_block(usai);
                self.load_place(&tempat, &v.ty)
            }
            _ => v.clone(),
        }
    }

    /// Salin-dalam setiap elemen buffer `ptr` sepanjang `n`, di tempat.
    fn salin_tiap(&mut self, ptr: &str, n: &str, elem: &JrgType) {
        let i = self.alloca_raw("sti.", "i64", Some(8));
        self.emit(format!("store i64 0, ptr {}", i));
        let (cek, badan, usai) = (self.fresh_label("st.cek."), self.fresh_label("st.badan."),
                                  self.fresh_label("st.usai."));
        self.terminate(format!("br label %{}", cek));
        self.start_block(cek.clone());
        let iv = self.load_place(&i, &JrgType::lebar_mesin());
        let c = self.fresh("stc.");
        self.emit(format!("{} = icmp slt i64 {}, {}", c, iv.text, n));
        self.terminate(format!("br i1 {}, label %{}, label %{}", c, badan, usai));
        self.start_block(badan);
        let ep = self.fresh("stp.");
        self.emit(format!("{} = getelementptr {}, ptr {}, i64 {}", ep, elem.llvm_ty(), ptr, iv.text));
        let ev = self.load_place(&ep, elem);
        let baru = self.salin_dalam(&ev);
        self.emit(format!("store {} {}, ptr {}", elem.llvm_ty(), baru.text, ep));
        let iv2 = self.load_place(&i, &JrgType::lebar_mesin());
        let inc = self.fresh("stn.");
        self.emit(format!("{} = add i64 {}, 1", inc, iv2.text));
        self.emit(format!("store i64 {}, ptr {}", inc, i));
        if !self.is_terminated() { self.terminate(format!("br label %{}", cek)); }
        self.start_block(usai);
    }

    /// `(data, panjang)` sebuah slice.
    pub fn bagian_slice(&mut self, v: &Val) -> (String, String) {
        let p = self.fresh("bsp.");
        self.emit(format!("{} = extractvalue %JrgSlice {}, 0", p, v.text));
        let n = self.fresh("bsn.");
        self.emit(format!("{} = extractvalue %JrgSlice {}, 1", n, v.text));
        (p, n)
    }

    /// Panggilan bawaan yang hasilnya bisa berupa ISI salah satu argumennya (`ys.first()`,
    /// `o.unwrap()`, `arr::get_or(ys, i, d)`): ada argumen yang memuat penyangga di dalamnya.
    /// Fungsi milik program selalu menjawab nilai miliknya sendiri.
    fn hasil_menumpang(&self, e: &Expr) -> bool {
        let mut lokal = super::infer::Lokal::new();
        for lapis in &self.locals {
            for (n, (_, t)) in lapis { lokal.insert(n.clone(), t.clone()); }
        }
        let memuat = |x: &Expr| match self.tipe_ekspresi(x, &lokal, &self.cur_fn_generics, "") {
            Some(t) => self.isi_dalam_perlu_salin(&t),
            None => !matches!(x, Expr::Literal(..) | Expr::Closure { .. }),
        };
        match e {
            Expr::Call { func, args, .. } => {
                let milik_program = match &**func {
                    Expr::Ident(n, _) => self.lookup_local(n).is_none()
                        && self.tables.functions.contains_key(&self.k(n)),
                    Expr::PathExpr { segments, .. } => matches!(segments.as_slice(),
                        [ns, _] if self.unit_alias(ns).is_some()),
                    _ => false,
                };
                !milik_program && args.iter().any(memuat)
            }
            Expr::Method { obj, method, args, .. } => {
                let milik_program = match self.tipe_ekspresi(obj, &lokal, &self.cur_fn_generics, "") {
                    Some(JrgType::Struct(n)) | Some(JrgType::Enum(n)) =>
                        self.tables.find_method(&n, method).is_some(),
                    _ => false,
                };
                !milik_program && (memuat(obj) || args.iter().any(memuat))
            }
            _ => false,
        }
    }

    /// Apakah ekspresi ini PASTI menghasilkan buffer yang belum dipegang siapa
    /// pun?
    fn pasti_segar(e: &Expr) -> bool {
        match e {
            // Hasil pemanggilan, potongan, penyambungan, dan literal
            // semuanya buffer baru — masing-masing dialokasikan di tempat
            // pembuatannya.
            Expr::Call { .. } | Expr::Method { .. } | Expr::Slice { .. }
            | Expr::Array { .. } | Expr::ArrayRepeat { .. } => true,
            Expr::Binary { op: BinaryOp::Add, .. } => true,
            _ => false,
        }
    }

    /// Salin isi sebuah slice ke buffer baru.
    pub fn salin_slice(&mut self, v: &Val) -> Val {
        let JrgType::Slice(elem) = &v.ty else { return v.clone() };
        let elem = (**elem).clone();
        let ukuran = self.types.sizeof(&elem);
        let align = self.types.alignof(&elem);
        self.ensure_extern("declare ptr @jrg_alloc(i64, i64)", "jrg_alloc");
        self.ensure_extern(
            "declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)",
            "llvm.memcpy.p0.p0.i64");

        let p = self.fresh("cpp.");
        self.emit(format!("{} = extractvalue %JrgSlice {}, 0", p, v.text));
        let n = self.fresh("cpn.");
        self.emit(format!("{} = extractvalue %JrgSlice {}, 1", n, v.text));
        let byte = self.fresh("cpb.");
        self.emit(format!("{} = mul i64 {}, {}", byte, n, ukuran));
        let buf = self.fresh("cpbuf.");
        self.emit(format!("{} = call ptr @jrg_alloc(i64 {}, i64 {})", buf, byte, align));
        self.emit(format!(
            "call void @llvm.memcpy.p0.p0.i64(ptr {}, ptr {}, i64 {}, i1 false)",
            buf, p, byte));
        let a = self.fresh("cpv.");
        self.emit(format!("{} = insertvalue %JrgSlice undef, ptr {}, 0", a, buf));
        let b = self.fresh("cpv.");
        self.emit(format!("{} = insertvalue %JrgSlice {}, i64 {}, 1", b, a, n));
        Val { text: b, ty: v.ty.clone() }
    }

    pub fn str_concat(&mut self, lv: &Val, rv: &Val) -> Result<Val, String> {
        self.ensure_extern(
            "declare void @jrg_str_concat(ptr, i64, ptr, i64, ptr, ptr)", "jrg_str_concat");
        let (lptr, llen) = self.split_str(lv);
        let (rptr, rlen) = self.split_str(rv);
        let outp = self.alloca_raw("catp.", "ptr", None);
        let outl = self.alloca_raw("catl.", "i64", None);
        self.emit(format!("call void @jrg_str_concat(ptr {}, i64 {}, ptr {}, i64 {}, ptr {}, ptr {})",
            lptr, llen, rptr, rlen, outp, outl));
        self.join_str(&outp, &outl)
    }

    pub(crate) fn str_cmp(&mut self, op: &BinaryOp, lv: &Val, rv: &Val) -> Result<Val, String> {
        let (lptr, llen) = self.split_str(lv);
        let (rptr, rlen) = self.split_str(rv);
        match op {
            BinaryOp::Eq | BinaryOp::Ne => {
                self.ensure_extern("declare i32 @jrg_str_eq(ptr, i64, ptr, i64)", "jrg_str_eq");
                let r = self.fresh("streq.");
                self.emit(format!("{} = call i32 @jrg_str_eq(ptr {}, i64 {}, ptr {}, i64 {})", r, lptr, llen, rptr, rlen));
                let i1 = self.fresh("streqi1.");
                self.emit(format!("{} = icmp ne i32 {}, 0", i1, r));
                let out = self.from_i1(&i1);
                if *op == BinaryOp::Ne {
                    let r2 = self.fresh("strne.");
                    let i1b = self.to_i1(&out);
                    self.emit(format!("{} = xor i1 {}, true", r2, i1b));
                    return Ok(self.from_i1(&r2));
                }
                Ok(out)
            }
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                self.ensure_extern("declare i32 @jrg_str_lt(ptr, i64, ptr, i64)", "jrg_str_lt");
                let (a_ptr, a_len, b_ptr, b_len, negate) = match op {
                    BinaryOp::Lt => (lptr.clone(), llen.clone(), rptr.clone(), rlen.clone(), false),
                    BinaryOp::Ge => (lptr.clone(), llen.clone(), rptr.clone(), rlen.clone(), true),
                    BinaryOp::Gt => (rptr.clone(), rlen.clone(), lptr.clone(), llen.clone(), false),
                    BinaryOp::Le => (rptr.clone(), rlen.clone(), lptr.clone(), llen.clone(), true),
                    _ => unreachable!(),
                };
                let r = self.fresh("strlt.");
                self.emit(format!("{} = call i32 @jrg_str_lt(ptr {}, i64 {}, ptr {}, i64 {})", r, a_ptr, a_len, b_ptr, b_len));
                let i1 = self.fresh("strlti1.");
                self.emit(format!("{} = icmp ne i32 {}, 0", i1, r));
                if negate {
                    let r2 = self.fresh("strnlt.");
                    self.emit(format!("{} = xor i1 {}, true", r2, i1));
                    Ok(self.from_i1(&r2))
                } else {
                    Ok(self.from_i1(&i1))
                }
            }
            _ => unreachable!(),
        }
    }

    /// Split a `%JrgStr` value into its (ptr, len) scalar components — the
    /// calling convention every runtime string function actually uses.
    pub fn split_str(&mut self, v: &Val) -> (String, String) {
        let p = self.fresh("sp.");
        self.emit(format!("{} = extractvalue %JrgStr {}, 0", p, v.text));
        let l = self.fresh("sl.");
        self.emit(format!("{} = extractvalue %JrgStr {}, 1", l, v.text));
        (p, l)
    }

    /// Load a (ptr,len) pair written through two out-parameter allocas
    /// back into one `%JrgStr` Val — the mirror of `split_str`, used after
    /// any runtime call using the out-param string-return convention.
    pub fn join_str(&mut self, out_ptr_alloca: &str, out_len_alloca: &str) -> Result<Val, String> {
        let p = self.fresh("jp.");
        self.emit(format!("{} = load ptr, ptr {}", p, out_ptr_alloca));
        let l = self.fresh("jl.");
        self.emit(format!("{} = load i64, ptr {}", l, out_len_alloca));
        let s1 = self.fresh("js.");
        self.emit(format!("{} = insertvalue %JrgStr undef, ptr {}, 0", s1, p));
        let s2 = self.fresh("js.");
        self.emit(format!("{} = insertvalue %JrgStr {}, i64 {}, 1", s2, s1, l));
        Ok(Val { text: s2, ty: JrgType::Str })
    }

    // ── ternary / pipe ───────────────────────────────────────────────────

    fn codegen_ternary(&mut self, cond: &Expr, then_e: &Expr, else_e: &Expr, expected: Option<&JrgType>, _span: Span) -> Result<Val, String> {
        let campur = if expected.is_none() {
            use super::codegen_any::Cabang;
            self.jenis_cabang(&[Cabang::Ekspr(then_e), Cabang::Ekspr(else_e)])
        } else { None };
        let mut tipe = expected.cloned().or(campur)
            .or_else(|| self.peek_expr_type(then_e))
            .or_else(|| self.peek_expr_type(else_e))
            // Kalau kedua cabang literal angka, pakai bawaan yang SAMA dengan yang
            // dipakai literal itu di posisi mana pun.
            .or_else(|| tipe_bawaan_ekspresi(then_e))
            .or_else(|| tipe_bawaan_ekspresi(else_e));
        let cv = self.codegen_expr(cond, Some(&JrgType::Bool))?;
        let cv = self.coerce_longgar(&cv, &JrgType::Bool);
        let ci1 = self.to_i1(&cv);
        let then_lbl = self.fresh_label("tern.then.");
        let else_lbl = self.fresh_label("tern.else.");
        let merge_lbl = self.fresh_label("tern.end.");
        self.terminate(format!("br i1 {}, label %{}, label %{}", ci1, then_lbl, else_lbl));
        // Tipe yang tidak tertebak diambil dari cabang yang PERTAMA bernilai (dulu ditolak "butuh tipe
        // yang bisa disimpulkan"); tempatnya dibuat saat itu — `alloca` diangkat ke blok masuk.
        let mut slot: Option<String> = None;
        for (lbl, e) in [(then_lbl, then_e), (else_lbl, else_e)] {
            self.start_block(lbl);
            let v = self.codegen_expr(e, tipe.as_ref())?;
            if self.is_terminated() { continue; }
            if tipe.is_none() && v.ty != JrgType::Never { tipe = Some(v.ty.clone()); }
            if let Some(t) = tipe.clone().filter(|t| *t != JrgType::Unit) {
                let v = self.coerce(&v, &t);
                let tempat = match &slot { Some(s) => s.clone(), None => { let s = self.alloca_typed("tern.slot.", &t); slot = Some(s.clone()); s } };
                self.emit(format!("store {} {}, ptr {}", t.llvm_ty(), v.text, tempat));
            }
            self.terminate(format!("br label %{}", merge_lbl));
        }
        self.start_block(merge_lbl);
        match (tipe, slot) {
            (Some(t), Some(s)) => Ok(self.load_place(&s, &t)),
            (Some(JrgType::Unit), None) => Ok(Val::unit()),
            (Some(t), None) => Ok(Val { text: "undef".into(), ty: t }),
            (None, _) => Ok(Val { text: "undef".into(), ty: JrgType::Never }),
        }
    }

    /// Best-effort, side-effect-free type peek used only to give ternary a
    /// fighting chance at inferring its result type without an explicit …
    pub(crate) fn peek_expr_type(&self, e: &Expr) -> Option<JrgType> {
        match e {
            Expr::Ident(name, _) => self.lookup_local(name).map(|(_, t)| t),
            Expr::Literal(LitKind::Bool(_), _) => Some(JrgType::Bool),
            Expr::Literal(LitKind::Str(_), _) | Expr::Literal(LitKind::RawStr(_), _) => Some(JrgType::Str),
            Expr::Unary { op: UnaryOp::Neg, expr, .. } => self.peek_expr_type(expr),
            // `match` juga sebuah EKSPRESI, dan tipenya adalah tipe arm-nya.
            Expr::Match { arms, .. } => self.tipe_hasil_arm(arms),
            Expr::Call { func, .. } => {
                if let Expr::Ident(name, _) = func.as_ref() {
                    let f = self.tables.functions.get(&self.k(name))?;
                    let te = f.ret_type.as_ref()?;
                    let ctx = TypeResolveCtx { tables: &self.tables, subst: &TypeSubst::new() };
                    resolve_type_expr(te, &ctx).ok()
                } else { None }
            }
            _ => None,
        }
    }

    fn codegen_pipe(&mut self, lhs: &Expr, rhs: &Expr, expected: Option<&JrgType>, span: Span) -> Result<Val, String> {
        // `x |> f(args...)`  ==  `f(x, args...)`
        // `x |> f`           ==  `f(x)`
        match rhs {
            Expr::Call { func, args, span: cspan } => {
                let mut new_args = Vec::with_capacity(args.len() + 1);
                new_args.push(lhs.clone());
                new_args.extend(args.iter().cloned());
                self.codegen_call(func, &new_args, expected, *cspan)
            }
            other => self.codegen_call(&Box::new(other.clone()), std::slice::from_ref(lhs), expected, span),
        }
    }

    // ── casts ────────────────────────────────────────────────────────────

    fn codegen_cast(&mut self, e: &Expr, ty: &TypeExpr, span: Span) -> Result<Val, String> {
        if super::codegen_konversi::sasaran_alamat(ty) { return self.cast_alamat(e, span); }
        // Sasaran angka dan rune lewat aturan acuan; `bool`/`string` tetap
        // truthiness dan tampilan biasa.
        if let Some(s) = super::codegen_konversi::Sasaran::dari_tipe(ty) {
            // Literal bulat ke sasaran yang lebih lebar dari `i64` (`18446744073709551615 as uint`) diturunkan langsung
            // di tipe itu; tanpa petunjuk ia diperiksa sebagai `int` 64 bit dan ditolak, padahal acuan menerimanya.
            let lebar = match e {
                Expr::Literal(LitKind::Int(..), _) => self.resolve_type_pub(ty).ok()
                    .filter(|t| matches!(t, JrgType::U64 | JrgType::U128 | JrgType::I128)),
                _ => None,
            };
            let sasaran = self.resolve_type_pub(ty).ok();
            if sasaran == Some(JrgType::F128) { return self.cast_ke_f128(e, span); }
            // Rencana pecahan N6: `x as f32` menyempit; literal pecahan dibulatkan SEKALI dari teksnya (aturan L).
            if sasaran == Some(JrgType::F32) {
                if let Expr::Literal(lit @ LitKind::Float(..), _) = e {
                    return self.codegen_literal(lit, Some(&JrgType::F32), span);
                }
            }
            let v = self.codegen_expr(e, lebar.as_ref())?;
            let hasil = self.cast_eksplisit(&v, &s, span)?;
            return Ok(if sasaran == Some(JrgType::F32) { self.coerce_longgar(&hasil, &JrgType::F32) } else { hasil });
        }
        let target = self.resolve_type_pub(ty)?;
        let v = self.codegen_expr(e, None)?;
        self.do_cast(&v, &target, span)
    }

    /// Konversi yang DITULIS: jenis memang diminta berganti.
    pub fn do_cast(&mut self, v: &Val, target: &JrgType, span: Span) -> Result<Val, String> {
        let lama = std::mem::replace(&mut self.koersi_longgar, true);
        let r = self.do_cast_dalam(v, target, span);
        self.koersi_longgar = lama;
        r
    }

    fn do_cast_dalam(&mut self, v: &Val, target: &JrgType, _span: Span) -> Result<Val, String> {
        // Nilai bertag ke teks: tampilannya menurut tag saat jalan.
        if v.ty == JrgType::Any && *target == JrgType::Str { return self.tampilan_any(v, _span); }
        if matches!(v.ty, JrgType::Fn(..)) && *target == JrgType::Str { return Ok(self.tampilan_fungsi(v)); }
        // `str(x)` atas agregat adalah tampilannya — sama dengan yang dicetak `wok`.
        if *target == JrgType::Str && matches!(v.ty, JrgType::Array(..) | JrgType::Slice(_) | JrgType::Tuple(_)
            | JrgType::Struct(_) | JrgType::Enum(_) | JrgType::Dict(_) | JrgType::DictCampur(_) | JrgType::Unit | JrgType::Nil
            | JrgType::Sinkron(_) | JrgType::Chan(_) | JrgType::Masa(..) | JrgType::Alamat | JrgType::Vektor(_)) {
            return self.build_display_str(v);
        }
        if v.ty == *target { return Ok(v.clone()); }
        // `nil` boleh jadi `bool` (selalu `false`, diukur) tapi tidak boleh
        // jadi apa pun yang lain — `nil as int` ditolak acuannya.
        if v.ty == JrgType::Nil && *target == JrgType::Bool {
            return Ok(self.coerce(v, target));
        }
        let bisa_langsung = |t: &JrgType| t.is_numeric() || *t == JrgType::Bool || *t == JrgType::Rune;
        if bisa_langsung(&v.ty) && bisa_langsung(target) {
            return Ok(self.coerce(v, target));
        }
        // `bool(str)` bukan parsing, melainkan truthiness: diukur, `bool("0")`
        // bernilai **true** karena panjangnya 1.
        if v.ty == JrgType::Str && *target == JrgType::Bool {
            return Ok(self.coerce(v, target));
        }
        if v.ty.is_numeric() && *target == JrgType::Str {
            return self.num_to_str(v);
        }
        if v.ty == JrgType::F128 && *target == JrgType::Str { return self.teks_f128(v); }
        if v.ty == JrgType::F128 && target.is_float() { return Ok(self.f128_sempit(v, target)); }
        if *target == JrgType::F128 && v.ty.is_numeric() { return Ok(self.coerce_longgar(v, target)); }
        if v.ty == JrgType::Bool && *target == JrgType::Str {
            return self.bool_to_str(v);
        }
        if v.ty == JrgType::Rune && *target == JrgType::Str {
            return self.rune_to_str(v);
        }
        Err(format!("cast dari `{}` ke `{}` tidak didukung", v.ty.display_name(), target.display_name()))
    }

    /// `@jrg.lebar_bulat(v)`: jumlah karakter `str(v)` (tanda ikut) lewat perbandingan pangkat sepuluh, tanpa bagi;
    /// `@jrg.tulis_bulat(v, ujung)`: tulis `str(v)` mundur dari `ujung`, dua digit sekali dari tabel "00".."99".
    pub(crate) fn pastikan_tulis_bulat(&mut self) {
        if !self.declared_externs.insert("jrg.tulis_bulat".to_string()) { return; }
        self.tambah_definisi(format!("@jrg.tulis_bulat.dg = private unnamed_addr constant [200 x i8] c\"{}\", align 2\n\
define internal i64 @jrg.lebar_bulat(i64 %v) nounwind readnone {{\n\
entry:\n  %neg = icmp slt i64 %v, 0\n  %nv = sub i64 0, %v\n  %u = select i1 %neg, i64 %nv, i64 %v\n  br label %k\n\
k:\n  %n = phi i64 [1, %entry], [%n1, %lanjut]\n  %p = phi i64 [10, %entry], [%p1, %lanjut]\n\
  %lebih = icmp uge i64 %u, %p\n  %muat = icmp ult i64 %n, 19\n  %terus = and i1 %lebih, %muat\n\
  br i1 %terus, label %lanjut, label %selesai\n\
lanjut:\n  %n1 = add i64 %n, 1\n  %p1 = mul i64 %p, 10\n  br label %k\n\
selesai:\n  %t = zext i1 %neg to i64\n  %r = add i64 %n, %t\n  ret i64 %r\n}}\n\
define internal void @jrg.tulis_bulat(i64 %v, ptr %ujung) nounwind {{\n\
entry:\n  %neg = icmp slt i64 %v, 0\n  %nv = sub i64 0, %v\n  %u = select i1 %neg, i64 %nv, i64 %v\n\
  %besar0 = icmp uge i64 %u, 100\n  br i1 %besar0, label %dua, label %sisa\n\
dua:\n  %x = phi i64 [%u, %entry], [%q, %dua]\n  %i = phi ptr [%ujung, %entry], [%i1, %dua]\n\
  %q = udiv i64 %x, 100\n  %m = mul i64 %q, 100\n  %r = sub i64 %x, %m\n  %r2 = shl i64 %r, 1\n\
  %ts = getelementptr inbounds i8, ptr @jrg.tulis_bulat.dg, i64 %r2\n  %pasang = load i16, ptr %ts, align 1\n\
  %i1 = getelementptr i8, ptr %i, i64 -2\n  store i16 %pasang, ptr %i1, align 1\n\
  %lagi = icmp uge i64 %q, 100\n  br i1 %lagi, label %dua, label %sisa\n\
sisa:\n  %y = phi i64 [%u, %entry], [%q, %dua]\n  %j = phi ptr [%ujung, %entry], [%i1, %dua]\n\
  %dua_digit = icmp uge i64 %y, 10\n  br i1 %dua_digit, label %akhir2, label %akhir1\n\
akhir2:\n  %y2 = shl i64 %y, 1\n  %ts2 = getelementptr inbounds i8, ptr @jrg.tulis_bulat.dg, i64 %y2\n\
  %ps2 = load i16, ptr %ts2, align 1\n  %j2 = getelementptr i8, ptr %j, i64 -2\n  store i16 %ps2, ptr %j2, align 1\n\
  br label %tanda\n\
akhir1:\n  %y8 = trunc i64 %y to i8\n  %c = add i8 %y8, 48\n  %j1 = getelementptr i8, ptr %j, i64 -1\n\
  store i8 %c, ptr %j1\n  br label %tanda\n\
tanda:\n  %k = phi ptr [%j2, %akhir2], [%j1, %akhir1]\n  br i1 %neg, label %minus, label %usai\n\
minus:\n  %k2 = getelementptr i8, ptr %k, i64 -1\n  store i8 45, ptr %k2\n  br label %usai\n\
usai:\n  ret void\n}}\n", TABEL_DIGIT));
    }

    /// `@jrg_i64_teks`: bulat bertanda ke teks desimal di IR — digit ditulis dari belakang ke penyangga 20 byte di stack,
    /// lalu satu `jrg_alloc` seukuran hasil (tanpa mesin `fmt`; padanan runtime-nya sudah dibuang, runtime ringan R1). Nama `jrg_` membuat `emit`
    /// tetap memasang situs sebelum panggilannya, seperti dulu.
    fn pastikan_i64_teks(&mut self) {
        if !self.declared_externs.insert("jrg_i64_teks".to_string()) { return; }
        self.ensure_extern("declare ptr @jrg_alloc(i64, i64)", "jrg_alloc");
        self.ensure_extern("declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)", "llvm.memcpy.p0.p0.i64");
        // Dua digit per putaran dari tabel "00".."99", seperti `fmt` Rust.
        self.tambah_definisi(format!("@jrg_i64_teks.dg = private unnamed_addr constant [200 x i8] c\"{}\", align 2\n\
define internal void @jrg_i64_teks(i64 %v, ptr %op, ptr %ol) nounwind {{\n\
entry:\n  %buf = alloca [20 x i8], align 1\n  %neg = icmp slt i64 %v, 0\n  %nv = sub i64 0, %v\n\
  %u = select i1 %neg, i64 %nv, i64 %v\n  %besar0 = icmp uge i64 %u, 100\n  br i1 %besar0, label %dua, label %sisa\n\
dua:\n  %x = phi i64 [%u, %entry], [%q, %dua]\n  %i = phi i64 [20, %entry], [%i1, %dua]\n\
  %q = udiv i64 %x, 100\n  %m = mul i64 %q, 100\n  %r = sub i64 %x, %m\n  %r2 = shl i64 %r, 1\n\
  %ts = getelementptr inbounds i8, ptr @jrg_i64_teks.dg, i64 %r2\n  %pasang = load i16, ptr %ts, align 1\n\
  %i1 = sub i64 %i, 2\n  %p = getelementptr inbounds [20 x i8], ptr %buf, i64 0, i64 %i1\n  store i16 %pasang, ptr %p, align 1\n\
  %lagi = icmp uge i64 %q, 100\n  br i1 %lagi, label %dua, label %sisa\n\
sisa:\n  %y = phi i64 [%u, %entry], [%q, %dua]\n  %j = phi i64 [20, %entry], [%i1, %dua]\n  %dua_digit = icmp uge i64 %y, 10\n\
  br i1 %dua_digit, label %akhir2, label %akhir1\n\
akhir2:\n  %y2 = shl i64 %y, 1\n  %ts2 = getelementptr inbounds i8, ptr @jrg_i64_teks.dg, i64 %y2\n  %ps2 = load i16, ptr %ts2, align 1\n\
  %j2 = sub i64 %j, 2\n  %p2 = getelementptr inbounds [20 x i8], ptr %buf, i64 0, i64 %j2\n  store i16 %ps2, ptr %p2, align 1\n\
  br label %tanda\n\
akhir1:\n  %y8 = trunc i64 %y to i8\n  %c = add i8 %y8, 48\n  %j1 = sub i64 %j, 1\n\
  %p1 = getelementptr inbounds [20 x i8], ptr %buf, i64 0, i64 %j1\n  store i8 %c, ptr %p1\n  br label %tanda\n\
tanda:\n  %k = phi i64 [%j2, %akhir2], [%j1, %akhir1]\n  br i1 %neg, label %minus, label %salin\n\
minus:\n  %k2 = sub i64 %k, 1\n  %pt = getelementptr inbounds [20 x i8], ptr %buf, i64 0, i64 %k2\n  store i8 45, ptr %pt\n\
  br label %salin\n\
salin:\n  %awal = phi i64 [%k, %tanda], [%k2, %minus]\n  %n = sub i64 20, %awal\n\
  %src = getelementptr inbounds [20 x i8], ptr %buf, i64 0, i64 %awal\n  %dst = call ptr @jrg_alloc(i64 %n, i64 1)\n\
  call void @llvm.memcpy.p0.p0.i64(ptr %dst, ptr %src, i64 %n, i1 false)\n\
  store ptr %dst, ptr %op\n  store i64 %n, ptr %ol\n  ret void\n}}\n", TABEL_DIGIT));
    }

    fn num_to_str(&mut self, v: &Val) -> Result<Val, String> {
        if v.ty == JrgType::F128 { return self.teks_f128(v); }
        let outp = self.alloca_raw("nsp.", "ptr", None);
        let outl = self.alloca_raw("nsl.", "i64", None);
        match &v.ty {
            JrgType::I8 | JrgType::I16 | JrgType::I32 | JrgType::I64 => {
                self.pastikan_i64_teks();
                let v64 = self.coerce_longgar(v, &JrgType::lebar_mesin());
                self.emit(format!("call void @jrg_i64_teks(i64 {}, ptr {}, ptr {})", v64.text, outp, outl));
            }
            JrgType::U8 | JrgType::U16 | JrgType::U32 | JrgType::U64 => {
                self.ensure_extern("declare void @jrg_u64_to_str(i64, ptr, ptr)", "jrg_u64_to_str");
                let v64 = self.coerce_longgar(v, &JrgType::U64);
                self.emit(format!("call void @jrg_u64_to_str(i64 {}, ptr {}, ptr {})", v64.text, outp, outl));
            }
            JrgType::I128 => {
                self.ensure_extern("declare void @jrg_i128_to_str(i64, i64, ptr, ptr)", "jrg_i128_to_str");
                let (lo, hi) = self.split_i128(v);
                self.emit(format!("call void @jrg_i128_to_str(i64 {}, i64 {}, ptr {}, ptr {})", lo, hi, outp, outl));
            }
            JrgType::U128 => {
                self.ensure_extern("declare void @jrg_u128_to_str(i64, i64, ptr, ptr)", "jrg_u128_to_str");
                let (lo, hi) = self.split_i128(v);
                self.emit(format!("call void @jrg_u128_to_str(i64 {}, i64 {}, ptr {}, ptr {})", lo, hi, outp, outl));
            }
            JrgType::F32 => {
                self.ensure_extern("declare void @jrg_f32_to_str(float, ptr, ptr)", "jrg_f32_to_str");
                self.emit(format!("call void @jrg_f32_to_str(float {}, ptr {}, ptr {})", v.text, outp, outl));
            }
            JrgType::F64 => {
                self.ensure_extern("declare void @jrg_f64_to_str(double, ptr, ptr)", "jrg_f64_to_str");
                self.emit(format!("call void @jrg_f64_to_str(double {}, ptr {}, ptr {})", v.text, outp, outl));
            }
            other => return Err(format!("konversi `{}` ke string belum didukung", other.display_name())),
        }
        self.join_str(&outp, &outl)
    }

    /// `{:.N}` — satu nilai dengan jumlah desimal tetap.
    pub fn str_desimal(&mut self, v: &Val, n: usize, span: Span) -> Result<Val, String> {
        let outp = self.alloca_raw("dsp.", "ptr", None);
        let outl = self.alloca_raw("dsl.", "i64", None);
        match &v.ty {
            JrgType::F64 | JrgType::F32 => {
                let d = if v.ty == JrgType::F32 {
                    self.do_cast(v, &JrgType::F64, span)?
                } else { v.clone() };
                self.ensure_extern(
                    "declare void @jrg_f64_to_str_desimal(double, i64, ptr, ptr)",
                    "jrg_f64_to_str_desimal");
                self.emit(format!(
                    "call void @jrg_f64_to_str_desimal(double {}, i64 {}, ptr {}, ptr {})",
                    d.text, n, outp, outl));
            }
            // Lebar 128 dan `u64`: digitnya utuh, dulu dipotong ke `i64` (AGI-20261119-49).
            JrgType::I128 | JrgType::U128 | JrgType::U64 => {
                self.ensure_extern("declare void @jrg_i128_to_str_desimal(i128, i32, i64, ptr, ptr)", "jrg_i128_to_str_desimal");
                let w = if v.ty == JrgType::U64 {
                    let r = self.fresh("ds128.");
                    self.emit(format!("{} = zext i64 {} to i128", r, v.text));
                    r
                } else { v.text.clone() };
                self.emit(format!("call void @jrg_i128_to_str_desimal(i128 {}, i32 {}, i64 {}, ptr {}, ptr {})",
                    w, (v.ty == JrgType::U128) as i32, n, outp, outl));
            }
            t if t.is_int() => {
                let i = if v.ty == JrgType::lebar_mesin() { v.clone() }
                        else { self.do_cast(v, &JrgType::lebar_mesin(), span)? };
                self.ensure_extern(
                    "declare void @jrg_i64_to_str_desimal(i64, i64, ptr, ptr)",
                    "jrg_i64_to_str_desimal");
                self.emit(format!(
                    "call void @jrg_i64_to_str_desimal(i64 {}, i64 {}, ptr {}, ptr {})",
                    i.text, n, outp, outl));
            }
            JrgType::F128 => {
                let p = self.alloca_raw("f128.", "fp128", Some(16));
                self.emit(format!("store fp128 {}, ptr {}, align 16", v.text, p));
                self.ensure_extern("declare void @jrg_f128_to_str_desimal(ptr, i64, ptr, ptr)", "jrg_f128_to_str_desimal");
                self.emit(format!("call void @jrg_f128_to_str_desimal(ptr {}, i64 {}, ptr {}, ptr {})", p, n, outp, outl));
            }
            // Nilai bertag: golongannya dibaca saat jalan, kalimat gagalnya sama dengan acuan.
            JrgType::Any => return self.str_desimal_bertag(v, n, span),
            other => return Err(format!(
                "[{}:{}] str::format: spec `{{:.{}}}` cuma untuk angka, dapat `{}`",
                span.lo.0, span.hi.0, n, other.display_name())),
        }
        self.join_str(&outp, &outl)
    }

    fn str_desimal_bertag(&mut self, v: &Val, n: usize, span: Span) -> Result<Val, String> {
        use super::codegen_any::{TAG_FLOAT, TAG_INT};
        let slot = self.alloca_typed("dsa.", &JrgType::Str);
        let kata = self.fresh("dsa.");
        self.emit(format!("{} = extractvalue %JrgAny {}, 0", kata, v.text));
        let tag = self.fresh("dsa.");
        self.emit(format!("{} = and i32 {}, 255", tag, kata));
        let (lb, lf, ll, akhir) = (self.fresh_label("dsa.int."), self.fresh_label("dsa.float."),
                                   self.fresh_label("dsa.lain."), self.fresh_label("dsa.end."));
        self.terminate(format!("switch i32 {}, label %{} [ i32 {}, label %{} i32 {}, label %{} ]",
            tag, ll, TAG_INT, lb, TAG_FLOAT, lf));
        for (lbl, ty) in [(lb, JrgType::int_bawaan()), (lf, JrgType::F64)] {
            self.start_block(lbl);
            let x = self.buka_any(v, &ty, span)?;
            let t = self.str_desimal(&x, n, span)?;
            self.emit(format!("store %JrgStr {}, ptr {}", t.text, slot));
            self.terminate(format!("br label %{}", akhir));
        }
        self.start_block(ll);
        let nama = self.typeof_any(v)?;
        let tempat = self.spill_to_place(&nama);
        let isi = self.lokal_sementara(tempat, JrgType::Str, span);
        let teks = |t: String| Expr::Literal(LitKind::Str(t), span);
        let pesan = Expr::Binary { op: BinaryOp::Add, span, rhs: Box::new(teks("`".into())),
            lhs: Box::new(Expr::Binary { op: BinaryOp::Add, span, rhs: Box::new(isi),
                lhs: Box::new(teks(format!("str::format: spec `{{:.{}}}` cuma untuk angka, dapat `", n))), lit_pecahan: false }),
            lit_pecahan: false };
        let p = self.codegen_expr(&pesan, None)?;
        self.ensure_extern("declare void @jrg_panic(ptr, i64) cold nounwind noreturn", "jrg_panic");
        let (mp, ml) = self.split_str(&p);
        self.emit(format!("call void @jrg_panic(ptr {}, i64 {})", mp, ml));
        self.terminate("unreachable".to_string());
        self.start_block(akhir);
        Ok(self.load_place(&slot, &JrgType::Str))
    }

    /// `rune` → `string`: satu karakter, dikodekan UTF-8.
    fn rune_to_str(&mut self, v: &Val) -> Result<Val, String> {
        self.ensure_extern("declare void @jrg_char_to_str(i32, ptr, ptr)", "jrg_char_to_str");
        let outp = self.alloca_raw("rsp.", "ptr", None);
        let outl = self.alloca_raw("rsl.", "i64", None);
        self.emit(format!("call void @jrg_char_to_str(i32 {}, ptr {}, ptr {})", v.text, outp, outl));
        self.join_str(&outp, &outl)
    }

    fn bool_to_str(&mut self, v: &Val) -> Result<Val, String> {
        self.ensure_extern("declare void @jrg_bool_to_str(i32, ptr, ptr)", "jrg_bool_to_str");
        let outp = self.alloca_raw("bsp.", "ptr", None);
        let outl = self.alloca_raw("bsl.", "i64", None);
        let v32 = self.fresh("b32.");
        self.emit(format!("{} = zext i8 {} to i32", v32, v.text));
        self.emit(format!("call void @jrg_bool_to_str(i32 {}, ptr {}, ptr {})", v32, outp, outl));
        self.join_str(&outp, &outl)
    }

    pub fn split_i128(&mut self, v: &Val) -> (String, String) {
        let lo = self.fresh("lo.");
        self.emit(format!("{} = trunc i128 {} to i64", lo, v.text));
        let sh = self.fresh("sh.");
        self.emit(format!("{} = lshr i128 {}, 64", sh, v.text));
        let hi = self.fresh("hi.");
        self.emit(format!("{} = trunc i128 {} to i64", hi, sh));
        (lo, hi)
    }

    pub fn align_of_hint_pub(&self, ty: &JrgType) -> u64 {
        self.align_of_hint(ty)
    }
}

/// Literal bilangan bulat yang tidak muat di tipe tempatnya diturunkan backend ini.
fn pesan_literal_tak_muat(v: u128, ty: &JrgType, lo: i128, hi: i128) -> String {
    if *ty == JrgType::int_bawaan() {
        return format!("literal `{}` tidak muat di bilangan bulat 64 bit bertanda backend LLVM ({} sampai {}; dua \
            mesin lain menyimpan `int` 128 bit) — jalankan tanpa `--emit-llvm`, atau pakai float", v, lo, hi);
    }
    format!("literal `{}` tidak muat di `{}` ({} sampai {}) — backend LLVM menyimpan nilai selebar \
        anotasinya. Pakai tipe yang lebih lebar, atau jalankan tanpa `--emit-llvm`", v, ty.display_name(), lo, hi)
}

impl Codegen {
    /// `var x: T` berbendera yang dibaca sebelum diisi: gagal saat jalan dengan kalimat acuan.
    pub(crate) fn periksa_isi(&mut self, ptr: &str) {
        let Some((b, nama, tipe)) = self.bendera_isi.get(ptr).cloned() else { return };
        let (v, l_ok, l_gagal) = (self.fresh("isiv."), self.fresh_label("isi.ok."), self.fresh_label("isi.belum."));
        self.emit(format!("{} = load i1, ptr {}", v, b));
        self.terminate(format!("br i1 {}, label %{}, label %{}, !prof !1", v, l_ok, l_gagal));
        self.start_block(l_gagal);
        self.panik(&crate::interpreter::pesan_dibaca_sebelum_diisi(&nama, &tipe));
        self.start_block(l_ok);
    }
}

/// Tabel "00".."99" untuk penulis bulat di IR (`@jrg_i64_teks`, `@jrg.tulis_bulat`).
const TABEL_DIGIT: &str = "00010203040506070809101112131415161718192021222324252627282930313233343536373839404142434445464748495051525354555657585960616263646566676869707172737475767778798081828384858687888990919293949596979899";

/// Aturan L cuma untuk operand LANGSUNG (#1408): literal pecahan di wadah jadi `float`, wadah tak-literal (`[y]`) tanpa
/// petunjuk supaya isinya tidak disempitkan diam-diam; beda lebar diselesaikan `lebar_bersama` per elemen.
fn isi_tanpa_lebar_pecahan(t: &JrgType, e: &Expr) -> Option<JrgType> {
    fn sempit(t: &JrgType) -> bool {
        match t {
            JrgType::F32 | JrgType::F128 => true,
            JrgType::Array(e, _) | JrgType::Slice(e) | JrgType::Dict(e) => sempit(e),
            JrgType::Tuple(es) => es.iter().any(sempit),
            _ => false,
        }
    }
    fn literal_saja(e: &Expr) -> bool {
        match e {
            Expr::Literal(..) => true,
            Expr::Unary { op: UnaryOp::Neg, expr, .. } => literal_saja(expr),
            Expr::Array { elems, .. } | Expr::Tuple { elems, .. } => elems.iter().all(literal_saja),
            _ => false,
        }
    }
    if !matches!(e, Expr::Array { .. } | Expr::Tuple { .. }) || !sempit(t) { return Some(t.clone()); }
    if !literal_saja(e) { return None; }
    fn ada_pecahan(e: &Expr) -> bool {
        match e {
            Expr::Literal(LitKind::Float(..), _) => true,
            Expr::Unary { expr, .. } => ada_pecahan(expr),
            Expr::Array { elems, .. } | Expr::Tuple { elems, .. } => elems.iter().any(ada_pecahan),
            _ => false,
        }
    }
    // Literal bulat saja (`[2]`): tidak kena aturan L, jadi lebar lawannya tetap (bulat diterima kalau tepat).
    if !ada_pecahan(e) { return Some(t.clone()); }
    // Per posisi: cuma daun yang literalnya pecahan yang dilepas ke `float` (`(x, 0.5) == (2, 0.5)`: `2` tetap ikut `x`).
    fn dalam(t: &JrgType, e: &Expr) -> JrgType {
        match (t, e) {
            (JrgType::F32 | JrgType::F128, _) if ada_pecahan(e) => JrgType::pecahan_bawaan(),
            (JrgType::Tuple(ts), Expr::Tuple { elems, .. }) if ts.len() == elems.len() =>
                JrgType::Tuple(ts.iter().zip(elems).map(|(t, e)| dalam(t, e)).collect()),
            (JrgType::Array(x, n), Expr::Array { elems, .. }) => match elems.iter().find(|e| ada_pecahan(e)) {
                Some(e) => JrgType::Array(Box::new(dalam(x, e)), *n), None => t.clone() },
            (JrgType::Slice(x), Expr::Array { elems, .. }) => match elems.iter().find(|e| ada_pecahan(e)) {
                Some(e) => JrgType::Slice(Box::new(dalam(x, e))), None => t.clone() },
            _ => t.clone(),
        }
    }
    Some(dalam(t, e))
}
