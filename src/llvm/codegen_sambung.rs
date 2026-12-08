// src/llvm/codegen_sambung.rs — `a + b + c + ..` atas teks dalam satu alokasi, ditulis langsung di IR.
// Dulu tiap `+` menyalin hasil sementaranya, dan `str(x)` di tengah rantai membuat teks sementara lagi;
// operandnya tetap dievaluasi kiri ke kanan, sama dengan bentuk berpasangan.

use crate::lexer::Span;
use crate::parser::*;

use super::codegen::{Codegen, Val};
use super::types::JrgType;

/// Satu operand rantai: teks, bilangan bulat yang ditulis langsung, atau isi `str(x)` yang mungkin bulat
/// (ditulis langsung kalau ternyata `int`, selain itu lewat `str` seperti biasa).
enum Bagian<'a> { Teks(&'a Expr), Bulat(&'a Expr), IsiStr(&'a Expr) }

impl Codegen {
    /// `Some` kalau `lhs + rhs` adalah rantai teks yang bisa disambung sekaligus; `None` = jalur biasa.
    pub(crate) fn coba_sambung_teks(&mut self, lhs: &Expr, rhs: &Expr, span: Span) -> Option<Result<Val, String>> {
        let mut ops: Vec<&Expr> = vec![rhs];
        let mut kini = lhs;
        while let Expr::Binary { op: BinaryOp::Add, lhs: l, rhs: r, .. } = kini {
            ops.push(r);
            kini = l;
        }
        ops.push(kini);
        ops.reverse();
        if ops.len() < 3 || self.peek_expr_type(ops[0]) != Some(JrgType::Str) { return None; }
        let str_bawaan = self.cari_fn_bersarang("str").is_none() && !self.tables.functions.contains_key(&self.k("str"))
            && self.lookup_local("str").is_none();
        let mut bagian = Vec::with_capacity(ops.len());
        for e in &ops {
            let isi_str = match e {
                Expr::Call { func, args, .. } if str_bawaan && args.len() == 1
                    && matches!(&**func, Expr::Ident(n, _) if n == "str") => Some(&args[0]),
                _ => None,
            };
            // `str(x)` selalu teks: bulat ditulis langsung, yang lain lewat `str` seperti biasa.
            if let Some(a) = isi_str {
                bagian.push(if self.peek_expr_type(a) == Some(JrgType::int_bawaan()) { Bagian::Bulat(a) }
                    else if self.mungkin_bulat(a) { Bagian::IsiStr(a) } else { Bagian::Teks(e) });
                continue;
            }
            match self.peek_expr_type(e)? {
                JrgType::Str => bagian.push(Bagian::Teks(e)),
                t if t == JrgType::int_bawaan() => bagian.push(Bagian::Bulat(e)),
                _ => return None,
            }
        }
        Some(self.sambung_teks(&bagian, span))
    }

    /// Dugaan murah bahwa `e` bulat: literal bulat, jalur bertipe `int`, atau aritmetika atas keduanya.
    fn mungkin_bulat(&self, e: &Expr) -> bool {
        match e {
            Expr::Literal(LitKind::Int(_, _), _) => true,
            Expr::Ident(..) | Expr::Field { .. } | Expr::Index { .. } =>
                self.peek_expr_type(e).or_else(|| self.tipe_jalur(e)) == Some(JrgType::int_bawaan()),
            Expr::Binary { op: BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem, lhs, rhs, .. } =>
                self.mungkin_bulat(lhs) && self.mungkin_bulat(rhs),
            _ => false,
        }
    }

    fn sambung_teks(&mut self, bagian: &[Bagian], _span: Span) -> Result<Val, String> {
        // Operand dievaluasi kiri ke kanan dulu; tiap bagian jadi (bulat?, ptr, panjang-atau-nilai).
        let mut isi: Vec<(bool, String, String)> = Vec::with_capacity(bagian.len());
        for b in bagian {
            isi.push(match b {
                Bagian::Teks(e) => {
                    let v = self.codegen_expr(e, Some(&JrgType::Str))?;
                    if v.ty != JrgType::Str { return Err(format!("sambung teks: operand bertipe `{}`", v.ty.display_name())); }
                    let (p, l) = self.split_str(&v);
                    (false, p, l)
                }
                Bagian::IsiStr(e) => {
                    let v = self.codegen_expr(e, None)?;
                    if v.ty == JrgType::int_bawaan() { (true, String::new(), v.text) } else {
                        let t = self.do_cast(&v, &JrgType::Str, e.span())?;
                        let (p, l) = self.split_str(&t);
                        (false, p, l)
                    }
                }
                Bagian::Bulat(e) => {
                    let v = self.codegen_expr(e, Some(&JrgType::int_bawaan()))?;
                    if v.ty != JrgType::int_bawaan() { return Err(format!("sambung teks: operand bertipe `{}`", v.ty.display_name())); }
                    (true, String::new(), v.text)
                }
            });
        }
        self.pastikan_tulis_bulat();
        self.ensure_extern("declare ptr @jrg_alloc(i64, i64)", "jrg_alloc");
        self.ensure_extern("declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)", "llvm.memcpy.p0.p0.i64");
        self.ensure_extern("declare i1 @jrg_arena_perpanjang(ptr, i64, i64)", "jrg_arena_perpanjang");
        let mut panjang = Vec::with_capacity(isi.len());
        let mut total = "0".to_string();
        for (bulat, _, x) in &isi {
            let l = if *bulat {
                let l = self.fresh("sbw.");
                self.emit(format!("{} = call i64 @jrg.lebar_bulat(i64 {})", l, x));
                l
            } else { x.clone() };
            let t = self.fresh("sbt.");
            self.emit(format!("{} = add i64 {}, {}", t, total, l));
            total = t;
            panjang.push(l);
        }
        // Teks pertama yang berakhir di kursor arena diperpanjang di tempat (rantai `s = s + ..`); selain itu satu alokasi.
        let (dasar, mulai) = if !isi[0].0 {
            let tambah = self.fresh("sbx.");
            self.emit(format!("{} = sub i64 {}, {}", tambah, total, panjang[0]));
            let ok = self.fresh("sbo.");
            self.emit(format!("{} = call i1 @jrg_arena_perpanjang(ptr {}, i64 {}, i64 {})", ok, isi[0].1, panjang[0], tambah));
            let (ya, baru, usai) = (self.fresh_label("sb.tempat."), self.fresh_label("sb.baru."), self.fresh_label("sb.tulis."));
            self.terminate(format!("br i1 {}, label %{}, label %{}", ok, ya, baru));
            self.start_block(ya.clone());
            self.terminate(format!("br label %{}", usai));
            self.start_block(baru.clone());
            let o = self.fresh("sba.");
            self.emit(format!("{} = call ptr @jrg_alloc(i64 {}, i64 1)", o, total));
            self.emit(format!("call void @llvm.memcpy.p0.p0.i64(ptr {}, ptr {}, i64 {}, i1 false)", o, isi[0].1, panjang[0]));
            self.terminate(format!("br label %{}", usai));
            self.start_block(usai);
            let d = self.fresh("sbd.");
            self.emit(format!("{} = phi ptr [ {}, %{} ], [ {}, %{} ]", d, isi[0].1, ya, o, baru));
            (d, 1)
        } else {
            let o = self.fresh("sba.");
            self.emit(format!("{} = call ptr @jrg_alloc(i64 {}, i64 1)", o, total));
            (o, 0)
        };
        let mut off = if mulai == 1 { panjang[0].clone() } else { "0".to_string() };
        for i in mulai..isi.len() {
            let (bulat, p, x) = isi[i].clone();
            let ke = self.fresh("sbk.");
            self.emit(format!("{} = getelementptr i8, ptr {}, i64 {}", ke, dasar, off));
            if bulat {
                let ujung = self.fresh("sbu.");
                self.emit(format!("{} = getelementptr i8, ptr {}, i64 {}", ujung, ke, panjang[i]));
                self.emit(format!("call void @jrg.tulis_bulat(i64 {}, ptr {})", x, ujung));
            } else {
                self.emit(format!("call void @llvm.memcpy.p0.p0.i64(ptr {}, ptr {}, i64 {}, i1 false)", ke, p, x));
            }
            let o2 = self.fresh("sbf.");
            self.emit(format!("{} = add i64 {}, {}", o2, off, panjang[i]));
            off = o2;
        }
        let outp = self.alloca_raw("sbp.", "ptr", None);
        let outl = self.alloca_raw("sbl.", "i64", None);
        self.emit(format!("store ptr {}, ptr {}", dasar, outp));
        self.emit(format!("store i64 {}, ptr {}", total, outl));
        self.join_str(&outp, &outl)
    }
}

impl Codegen {
    /// `get_place(e)` akan menjawab tempat bertag: elemen/kunci wadah bernilai bertag atau field bertag.
    /// Tipe BACA-nya bisa lain (dict campur mengingat jenis tiap kunci), jadi yang ditanya tipe wadahnya.
    pub(crate) fn tempat_bertag(&self, e: &Expr) -> bool {
        let bertag = |t: &JrgType| matches!(t, JrgType::Any);
        match e {
            Expr::Index { obj, .. } => match self.peek_expr_type(obj) {
                // Struct hasil `json::merge`: tiap field-nya nilai bertag di dict isinya.
                Some(t) if self.asal_lebih(&t).is_some() => true,
                Some(JrgType::DictCampur(_)) => true,
                Some(JrgType::Dict(v) | JrgType::Slice(v) | JrgType::Array(v, _)) => bertag(&v),
                _ => false,
            },
            Expr::Field { obj, field, .. } => match self.peek_expr_type(obj) {
                Some(t) if self.asal_lebih(&t).is_some() => field != super::codegen_gabung::ISI_LEBIH,
                Some(JrgType::DictCampur(_)) => true,
                Some(JrgType::Dict(v)) => bertag(&v),
                Some(JrgType::Struct(n)) => self.types.structs.get(&n)
                    .and_then(|s| s.field_type(field)).is_some_and(|t| bertag(&t.tanpa_kotak())),
                _ => false,
            },
            _ => false,
        }
    }

    /// `x[i] = v` atas lokal bertag atau tempat antara bertag (`d[k][i] = v`, dicari sesudah sisi kanan): isinya
    /// dibuka menurut tag saat jalan sebagai `array<any>`/`dict<any>`, ditulis lewat penugasan biasa, dikotakkan
    /// kembali; jenis lain gagal saat jalan dengan kalimat acuan.
    pub(crate) fn tulis_indeks_bertag(&mut self, wadah: &Expr, indeks: &Expr, nilai: &Expr, span: Span)
        -> Result<(), String> {
        use super::codegen_any::{TAG_DICT, TAG_SLICE};
        let v = self.codegen_expr(nilai, None)?;
        let v = self.ambil_milik(nilai, v)?;
        let vk = self.kotak_any(&v, span)?;
        let nilai_slot = self.alloca_typed("tbn.", &JrgType::Any);
        self.emit(format!("store %JrgAny {}, ptr {}", vk.text, nilai_slot));
        let slot = match wadah {
            // Tangkapan closure tinggal di sel heap-nya: tempatnya dari `get_place`, bukan slot lokalnya.
            Expr::Ident(nama, _) if self.lookup_local(nama).is_some() && !self.tangkapan.contains(nama) =>
                self.lookup_local(nama).ok_or("lokal bertag hilang")?.0,
            Expr::Ident(..) => self.get_place(wadah)?.0,
            _ => {
                // Kunci antara yang hilang ditunjuk di tempat antaranya, seperti acuan.
                let lama = self.masuk_span(wadah.span());
                self.tulis_antara = true;
                let r = self.get_place(wadah);
                self.pulih_span(lama);
                let (p, t) = r?;
                if t != JrgType::Any { return Err(format!("tempat bertag ternyata `{}`", t.display_name())); }
                p
            }
        };
        let x = self.load_place(&slot, &JrgType::Any);
        let tag = self.tag_any(&x);
        let (l_arr, l_cek, l_dict, l_lain, usai) = (self.fresh_label("tb.arr."), self.fresh_label("tb.cek."),
            self.fresh_label("tb.dict."), self.fresh_label("tb.lain."), self.fresh_label("tb.usai."));
        let (ca, cd) = (self.fresh("tba."), self.fresh("tbd."));
        self.emit(format!("{} = icmp eq i32 {}, {}", ca, tag.text, TAG_SLICE));
        self.terminate(format!("br i1 {}, label %{}, label %{}", ca, l_arr, l_cek));
        self.start_block(l_cek);
        self.emit(format!("{} = icmp eq i32 {}, {}", cd, tag.text, TAG_DICT));
        self.terminate(format!("br i1 {}, label %{}, label %{}", cd, l_dict, l_lain));
        for (lbl, wadah) in [(l_arr, JrgType::Slice(Box::new(JrgType::Any))), (l_dict, JrgType::Dict(Box::new(JrgType::Any)))] {
            self.start_block(lbl);
            let isi = self.buka_any(&x, &wadah, span)?;
            let tmp = self.alloca_typed("tbw.", &wadah);
            self.emit(format!("store {} {}, ptr {}", wadah.llvm_ty(), isi.text, tmp));
            self.push_scope();
            self.define_local("$tulis_wadah", tmp.clone(), wadah.clone());
            self.define_local("$tulis_nilai", nilai_slot.clone(), JrgType::Any);
            let tugas = AssignStmt { bentuk_f32: Default::default(),
                targets: vec![Expr::Index { obj: Box::new(Expr::Ident("$tulis_wadah".into(), span)),
                    idx: Box::new(indeks.clone()), span }],
                op: AssignOp::Eq, values: vec![Expr::Ident("$tulis_nilai".into(), span)], span,
            };
            let lama = self.masuk_span(span);
            let r = self.codegen_assign(&tugas);
            self.pulih_span(lama);
            self.pop_scope();
            r?;
            let baru = self.load_place(&tmp, &wadah);
            let k = self.kotak_any(&baru, span)?;
            self.emit(format!("store %JrgAny {}, ptr {}", k.text, slot));
            if !self.terminated { self.terminate(format!("br label %{}", usai)); }
        }
        self.start_block(l_lain);
        // Lokasinya sasaran `x[i]`, bukan seluruh penugasan — seperti acuan.
        let lama = self.masuk_span(span);
        self.panik_tipe_any(&x, crate::interpreter::galat_index::tak_bisa_ditulis_lewat_index);
        self.pulih_span(lama);
        self.start_block(usai);
        Ok(())
    }
}
