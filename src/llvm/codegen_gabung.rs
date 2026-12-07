//! `json::merge` atas struct di backend LLVM. Acuan menjawab struct yang boleh membawa field tambahan atau berjenis
//! lain; tata letak struct di sini tetap, jadi hasilnya "struct lebih": struct sintetis yang isinya satu dict bertag.

use super::codegen::{Codegen, Val};
use super::types::{JrgType, StructLayout};
use crate::lexer::Span;
use crate::parser::*;

/// Satu-satunya field struct lebih — nama yang tidak bisa ditulis pemakai, jadi `m.isi` tetap kunci dict biasa.
pub(crate) const ISI_LEBIH: &str = "\u{1}isi";

/// Label struct lebih untuk struct `p`: nomor label `0` tidak pernah dibagikan `ruang_tipe`, dan `bersih` membuangnya.
pub(crate) fn nama_lebih(p: &str) -> String { format!("{}{}0", p, crate::ruang_tipe::PENANDA) }

/// Kunci yang dibaca atau ditulis lewat struct lebih: `m.f` (nama tertulis) atau `m[k]` (ekspresi).
pub(crate) enum KunciLebih<'a> { Field(&'a str), Indeks(&'a Expr) }

impl Codegen {
    /// Struct `p` asal sebuah struct lebih, kalau `t` memang struct lebih.
    pub(crate) fn asal_lebih(&self, t: &JrgType) -> Option<String> {
        let JrgType::Struct(n) = t else { return None };
        let p = n.strip_suffix(&format!("{}0", crate::ruang_tipe::PENANDA))?;
        self.types.structs.get(n)?.field_index(ISI_LEBIH)?;
        Some(p.to_string())
    }

    pub(crate) fn tipe_lebih(&mut self, p: &str) -> JrgType {
        let n = nama_lebih(p);
        self.types.register_struct(StructLayout { name: n.clone(), fields: vec![(ISI_LEBIH.into(), JrgType::Dict(Box::new(JrgType::Any)))] });
        JrgType::Struct(n)
    }

    fn bungkus_lebih(&mut self, d: &Val, p: &str) -> Val {
        let t = self.tipe_lebih(p);
        let r = self.fresh("lbh.");
        self.emit(format!("{} = insertvalue {} undef, %JrgDict {}, 0", r, t.llvm_ty(), d.text));
        Val { text: r, ty: t }
    }

    /// Dict bertag sebuah struct lebih (salinan bersama penyimpannya; pemakai yang menulis menyalin lebih dulu).
    pub(crate) fn isi_lebih(&mut self, v: &Val) -> Val {
        let r = self.fresh("lbi.");
        self.emit(format!("{} = extractvalue {} {}, 0", r, v.ty.llvm_ty(), v.text));
        Val { text: r, ty: JrgType::Dict(Box::new(JrgType::Any)) }
    }

    /// Struct, struct lebih atau dict sebagai `dict<any>`; `None` untuk yang lain.
    fn dict_bertag_dari(&mut self, v: &Val, span: Span) -> Option<Result<Val, String>> {
        if self.asal_lebih(&v.ty).is_some() { return Some(Ok(self.isi_lebih(v))); }
        let any = JrgType::Dict(Box::new(JrgType::Any));
        match &v.ty {
            JrgType::Dict(_) | JrgType::DictCampur(_) => {
                let d = super::codegen_any::samakan_dict(v);
                Some(Ok(self.coerce(&d, &any)))
            }
            JrgType::Struct(n) => {
                let field = self.types.structs.get(n)?.fields.clone();
                if field.is_empty() { return Some(Ok(Val { text: "zeroinitializer".into(), ty: any })); }
                let tempat = self.spill_to_place(v);
                let e = self.lokal_sementara(tempat, v.ty.clone(), span);
                let teks = |t: &str| Expr::Literal(LitKind::Str(t.to_string()), span);
                let pasangan: Vec<Expr> = field.iter().map(|(f, _)| Expr::Array { elems: vec![teks(f),
                    Expr::Field { obj: Box::new(e.clone()), field: f.clone(), span }], span }).collect();
                let ex = Expr::Call { func: Box::new(Expr::PathExpr {
                    segments: vec![String::new(), "dict".into(), "from_pairs".into()], span }),
                    args: vec![Expr::Array { elems: pasangan, span }], span };
                let ruang = std::mem::replace(&mut self.baca_semua_field, true);
                let d = self.codegen_expr(&ex, None);
                self.baca_semua_field = ruang;
                Some(d.map(|d| { let d = super::codegen_any::samakan_dict(&d); self.coerce(&d, &any) }))
            }
            _ => None,
        }
    }

    /// Struct yang hasilnya ditiru: tanpa field privat (kunci dinamis tidak bisa menegakkan privasi) dan tanpa hook
    /// tampil (struct lebih ditampilkan sendiri).
    fn struct_bisa_lebih(&self, p: &str) -> Result<(), String> {
        let dasar = super::generik::dasar(p);
        let layout = self.types.structs.get(p).ok_or_else(|| format!("struct `{}` tidak dikenal", p))?;
        let tampil = super::modul::tampil(dasar).to_string();
        if let Some((f, _)) = layout.fields.iter().find(|(f, _)| crate::vm::visibilitas::periksa(dasar, f, None).is_err()) {
            return Err(format!("`json::merge` atas struct `{}` yang punya field privat (`{}`) belum bisa di backend LLVM: \
                field hasilnya dibaca lewat kunci yang baru diketahui saat jalan, jadi privasinya tidak bisa ditegakkan — \
                ubah dulu jadi dict, mis. `dict {{ ...p }}`", tampil, f));
        }
        if self.punya_hook_tampil(&JrgType::Struct(p.to_string())) {
            return Err(format!("`json::merge` atas struct `{}` yang punya `to_string` belum bisa di backend LLVM: \
                hasilnya bisa membawa field tambahan, dan hook-nya tidak bisa dipanggil atasnya", tampil));
        }
        Ok(())
    }

    /// Tipe `json::merge(a, b)` yang akan jadi struct lebih, sebelum diturunkan (argumen fungsi bertipe struct asalnya):
    /// label dari argumen struct TERAKHIR, aturan yang sama dengan `gabung_json_struct`.
    pub(crate) fn duga_gabung_struct(&mut self, e: &Expr) -> Option<JrgType> {
        let Expr::Call { func, args, .. } = e else { return None };
        let Expr::PathExpr { segments, .. } = func.as_ref() else { return None };
        if args.len() != 2 || segments.iter().map(String::as_str).filter(|s| !s.is_empty()).collect::<Vec<_>>() != ["json", "merge"] {
            return None;
        }
        let label = |cg: &Self, a: &Expr| match (a, cg.peek_expr_type(a)) {
            (_, Some(t)) if cg.asal_lebih(&t).is_some() => cg.asal_lebih(&t),
            (_, Some(JrgType::Struct(n))) if cg.types.structs.contains_key(&n) => Some(n),
            (Expr::Struct { ty: crate::parser::TypeExpr::Named(nt), .. }, _)
                if nt.package.is_none() && cg.tables.structs.contains_key(&nt.name) => Some(nt.name.clone()),
            _ => None,
        };
        let p = label(self, &args[1]).or_else(|| label(self, &args[0]))?;
        if self.struct_bisa_lebih(&p).is_err() { return None; }
        Some(self.tipe_lebih(&p))
    }

    /// `json::merge(a, b)` dengan sedikitnya satu struct: struct lebih berlabel struct TERAKHIR (acuan: `merge(P, Q)` adalah
    /// `Q`), isinya `dict::merge` kedua argumen sebagai dict — yang sesudah menimpa yang sebelum.
    pub(crate) fn gabung_json_struct(&mut self, args: &[Expr], span: Span) -> Option<Result<Val, String>> {
        let mut nilai = Vec::new();
        for a in args {
            match self.codegen_expr(a, None) { Ok(v) => nilai.push(v), Err(g) => return Some(Err(g)) }
        }
        let label = |cg: &Self, v: &Val| cg.asal_lebih(&v.ty).or_else(|| match &v.ty {
            JrgType::Struct(n) if cg.types.structs.contains_key(n) => Some(n.clone()), _ => None });
        let p = label(self, &nilai[1]).or_else(|| label(self, &nilai[0]))?;
        if let Err(g) = self.struct_bisa_lebih(&p) { return Some(Err(super::galat::tandai(span, g))); }
        // Pasangan yang bukan struct/dict: kalimat aritas-tipe acuan, saat jalan sesudah kedua argumen.
        if nilai.iter().any(|v| self.asal_lebih(&v.ty).is_none()
            && !matches!(v.ty, JrgType::Struct(_) | JrgType::Dict(_) | JrgType::DictCampur(_))) {
            let tipe: Vec<String> = nilai.iter().map(|v| v.ty.nama_typeof()).collect();
            self.panik(&crate::vm::value::perjelas_pesan_native_tipe("json::merge(a, b)".to_string(), &tipe));
            let l = self.fresh_label("lbg.");
            self.start_block(l);
            return Some(Ok(Val::unit()));
        }
        let mut id = Vec::new();
        for v in &nilai {
            let d = match self.dict_bertag_dari(v, span)? { Ok(d) => d, Err(g) => return Some(Err(g)) };
            let tempat = self.spill_to_place(&d);
            id.push(self.lokal_sementara(tempat, d.ty, span));
        }
        let gabung = Expr::Call { func: Box::new(Expr::PathExpr {
            segments: vec![String::new(), "dict".into(), "merge".into()], span }), args: id, span };
        let d = match self.codegen_expr(&gabung, None) { Ok(d) => d, Err(g) => return Some(Err(g)) };
        let d = super::codegen_any::samakan_dict(&d);
        let d = self.coerce(&d, &JrgType::Dict(Box::new(JrgType::Any)));
        // `dict::merge` menyalin pasangan dangkal: isinya disalin supaya tidak berbagi dengan argumennya.
        let d = self.salin_dalam(&d);
        Some(Ok(self.bungkus_lebih(&d, &p)))
    }

    /// Tempat dict isi sebuah struct lebih di `ptr`.
    fn tempat_isi_lebih(&mut self, ptr: &str, t: &JrgType) -> String {
        let r = self.fresh("lbt.");
        self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 0", r, t.llvm_ty(), ptr));
        r
    }

    /// Kunci sebagai teks: nama field tertulis, atau bentuk tampil indeksnya (acuan: `m[0]` mencari field `0`).
    fn kunci_lebih(&mut self, k: &KunciLebih, span: Span) -> Result<Val, String> {
        match k {
            KunciLebih::Field(f) => Ok(self.intern_string(f)),
            KunciLebih::Indeks(e) => self.kunci_dict(e, span),
        }
    }

    /// `m.f` / `m[k]` dibaca atas struct lebih: nilai bertag, atau kalimat acuan yang menyebut field yang ADA saat jalan.
    pub(crate) fn baca_lebih(&mut self, ptr: &str, t: &JrgType, k: KunciLebih, span: Span) -> Result<Val, String> {
        let p = self.asal_lebih(t).expect("struct lebih");
        if let KunciLebih::Field(f) = k {
            if self.tables.find_method(&p, f).is_some() {
                return Err(super::galat::tandai(span, crate::interpreter::galat_index::metode_tanpa_kurung(&p, f)));
            }
        }
        let kv = self.kunci_lebih(&k, span)?;
        let dp = self.tempat_isi_lebih(ptr, t);
        let any = JrgType::Any;
        let d = self.load_place(&dp, &JrgType::Dict(Box::new(any.clone())));
        let (idx, data, n) = self.cari_kunci(&d, &any, &kv);
        let ada = self.fresh("lbba.");
        self.emit(format!("{} = icmp sge i64 {}, 0", ada, idx));
        let (ok, hilang) = (self.fresh_label("lbbok."), self.fresh_label("lbbhilang."));
        self.terminate_unlikely_true(&ada, &ok, &hilang);
        self.start_block(hilang);
        let uk = self.ukuran_pasangan(&any);
        let tampil = super::modul::tampil(super::generik::dasar(&p)).to_string();
        match k {
            KunciLebih::Field(f) => self.panik_tak_punya_lebih(&data, &n, &p, f),
            // `m[k]`: `galat_index::field_hilang`.
            KunciLebih::Indeks(_) => {
                self.ensure_extern("declare void @jrg_panic_field_hilang(ptr, i64, i64, ptr, i64, ptr, i64) cold nounwind noreturn",
                                   "jrg_panic_field_hilang");
                let nm = self.intern_string(&tampil);
                let ((kp, kl), (np, nl)) = (self.split_str(&kv), self.split_str(&nm));
                self.emit(format!("call void @jrg_panic_field_hilang(ptr {}, i64 {}, i64 {}, ptr {}, i64 {}, ptr {}, i64 {})",
                                  data, n, uk, kp, kl, np, nl));
            }
        }
        self.terminate("unreachable".to_string());
        self.start_block(ok);
        let pty = self.tipe_pasangan(&any);
        let (slot, vp) = (self.fresh("lbbs."), self.fresh("lbbv."));
        self.emit(format!("{} = getelementptr {}, ptr {}, i64 {}", slot, pty, data, idx));
        self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 1", vp, pty, slot));
        Ok(self.load_place(&vp, &any))
    }

    /// `m.q` / `m.q()`: kalimat method/field acuan (`struct P`), daftar field-nya disisipkan runtime.
    fn panik_tak_punya_lebih(&mut self, data: &str, n: &str, p: &str, f: &str) {
        let tampil = super::modul::tampil(super::generik::dasar(p)).to_string();
        let calon: Vec<String> = self.tables.silsilah(super::generik::dasar(p)).iter()
            .filter_map(|t| self.tables.impls.get(t)).flat_map(|m| m.keys().cloned()).collect();
        let saran = crate::diag::saran_nama_terdekat(f, calon.iter().map(|s| s.as_str()));
        let utuh = crate::interpreter::pesan_method_tak_ada(&format!("struct {}", tampil), f, "\u{0}", saran.as_deref());
        let (a, b) = utuh.split_once('\u{0}').expect("penanda daftar");
        self.ensure_extern("declare void @jrg_panic_field_dict(ptr, i64, i64, ptr, i64, ptr, i64) cold nounwind noreturn",
                           "jrg_panic_field_dict");
        let uk = self.ukuran_pasangan(&JrgType::Any);
        let (a, b) = (self.intern_string(a), self.intern_string(b));
        let ((ap, al), (bp, bl)) = (self.split_str(&a), self.split_str(&b));
        self.emit(format!("call void @jrg_panic_field_dict(ptr {}, i64 {}, i64 {}, ptr {}, i64 {}, ptr {}, i64 {})",
                          data, n, uk, ap, al, bp, bl));
    }

    /// `m.f(..)` atas struct lebih tanpa method `f` di struct asalnya: argumen dulu, lalu kalimat acuan.
    pub(crate) fn metode_tak_ada_lebih(&mut self, ptr: &str, t: &JrgType, f: &str, args: &[Expr]) -> Result<Val, String> {
        let p = self.asal_lebih(t).expect("struct lebih");
        for a in args { self.codegen_expr(a, None)?; }
        let dp = self.tempat_isi_lebih(ptr, t);
        let d = self.load_place(&dp, &JrgType::Dict(Box::new(JrgType::Any)));
        let (data, n) = self.bagian_dict(&d);
        self.panik_tak_punya_lebih(&data, &n, &p, f);
        self.terminate("unreachable".to_string());
        let l = self.fresh_label("lbm.");
        self.start_block(l);
        Ok(Val::unit())
    }

    /// TEMPAT `m.f` / `m[k]` di jalur tulis: field yang tidak ada gagal (acuan: menulis tidak menambah field).
    pub(crate) fn tempat_lebih(&mut self, ptr: &str, t: &JrgType, k: KunciLebih, antara: bool, span: Span)
        -> Result<(String, JrgType), String>
    {
        let p = self.asal_lebih(t).expect("struct lebih");
        let kv = self.kunci_lebih(&k, span)?;
        let dp = self.tempat_isi_lebih(ptr, t);
        let dt = JrgType::Dict(Box::new(JrgType::Any));
        let d = self.load_place(&dp, &dt);
        let (idx, data, n) = self.cari_kunci(&d, &JrgType::Any, &kv);
        let ada = self.fresh("lbta.");
        self.emit(format!("{} = icmp sge i64 {}, 0", ada, idx));
        let (ok, hilang) = (self.fresh_label("lbtok."), self.fresh_label("lbthilang."));
        self.terminate_unlikely_true(&ada, &ok, &hilang);
        self.start_block(hilang);
        // Saran ejaan dari field yang ada SAAT JALAN (field tambahan ikut), seperti acuan; kalimatnya templat dari sini.
        let tampil = super::modul::tampil(super::generik::dasar(&p)).to_string();
        let tanpa = crate::interpreter::galat_index::field_tak_dideklarasikan(&tampil, "\u{0}", None);
        let dengan = crate::interpreter::galat_index::field_tak_dideklarasikan(&tampil, "\u{0}", Some("\u{2}"));
        self.ensure_extern("declare void @jrg_panic_field_tulis(ptr, i64, i64, ptr, i64, ptr, i64, ptr, i64) cold nounwind noreturn",
                           "jrg_panic_field_tulis");
        let uk = self.ukuran_pasangan(&JrgType::Any);
        let (t1, t2) = (self.intern_string(&tanpa), self.intern_string(&dengan));
        let ((kp, kl), (ap, al), (bp, bl)) = (self.split_str(&kv), self.split_str(&t1), self.split_str(&t2));
        self.emit(format!("call void @jrg_panic_field_tulis(ptr {}, i64 {}, i64 {}, ptr {}, i64 {}, ptr {}, i64 {}, ptr {}, i64 {})",
                          data, n, uk, kp, kl, ap, al, bp, bl));
        self.terminate("unreachable".to_string());
        self.start_block(ok);
        let tk = self.spill_to_place(&kv);
        let kunci = self.lokal_sementara(tk, JrgType::Str, span);
        let isi = self.lokal_sementara(dp, dt, span);
        self.tulis_antara = antara;
        self.get_place(&Expr::Index { obj: Box::new(isi), idx: Box::new(kunci), span })
    }

    /// Struct lebih ke tempat bertipe `p` (argumen, `self`, anotasi): field tambahan gagal saat jalan, isi tiap field
    /// dibuka dengan pemeriksaan tagnya.
    pub(crate) fn lebih_ke_struct(&mut self, v: &Val, p: &str) -> Val {
        let sty = JrgType::Struct(p.to_string());
        let layout = self.types.structs.get(p).cloned().map(|l| l.fields).unwrap_or_default();
        let d = self.isi_lebih(v);
        let n = self.fresh("lbn.");
        self.emit(format!("{} = extractvalue %JrgDict {}, 1", n, d.text));
        let lebih = self.fresh("lbnb.");
        self.emit(format!("{} = icmp ne i64 {}, {}", lebih, n, layout.len()));
        let (salah, ok) = (self.fresh_label("lbks."), self.fresh_label("lbkok."));
        self.terminate_unlikely_true(&lebih, &salah, &ok);
        self.start_block(salah);
        let tampil = super::modul::tampil(super::generik::dasar(p)).to_string();
        let nama: Vec<&str> = layout.iter().map(|(f, _)| f.as_str()).collect();
        self.panik(&format!("struct `{0}` dari `json::merge` membawa field selain milik `{0}` (field-nya: {1}) — di backend \
            LLVM tata letak struct tetap, jadi ia tidak bisa masuk tempat bertipe `{0}`; baca field-nya lewat `m.f`/`m[\"f\"]`, \
            atau ubah dulu jadi dict, mis. `dict {{ ...p }}`", tampil, nama.join(", ")));
        self.start_block(ok);
        let tempat = self.spill_to_place(v);
        let mut kini = "undef".to_string();
        for (i, (f, ft)) in layout.iter().enumerate() {
            let sp = Span { lo: crate::lexer::BytePos(0), hi: crate::lexer::BytePos(0), file_id: 0 };
            let x = match self.baca_lebih(&tempat, &v.ty, KunciLebih::Field(f), sp) {
                Ok(x) => x,
                Err(g) => { self.panik(&g); let l = self.fresh_label("lbkx."); self.start_block(l); Val { text: "zeroinitializer".into(), ty: JrgType::Any } }
            };
            let x = self.coerce(&x, &ft.tanpa_kotak());
            let x = if let JrgType::Kotak(t) = ft { self.kotakkan_nilai(t, &x) } else { x };
            let r = self.fresh("lbk.");
            self.emit(format!("{} = insertvalue {} {}, {} {}, {}", r, sty.llvm_ty(), kini, ft.llvm_ty(), x.text, i));
            kini = r;
        }
        if layout.is_empty() { kini = "zeroinitializer".into(); }
        Val { text: kini, ty: sty }
    }

    /// Struct `p` ke tempat struct lebih (`var m = json::merge(..)` lalu `m = P { .. }`).
    pub(crate) fn struct_ke_lebih(&mut self, v: &Val, p: &str) -> Option<Val> {
        let sp = Span { lo: crate::lexer::BytePos(0), hi: crate::lexer::BytePos(0), file_id: 0 };
        let d = self.dict_bertag_dari(v, sp)?.ok()?;
        Some(self.bungkus_lebih(&d, p))
    }
}
