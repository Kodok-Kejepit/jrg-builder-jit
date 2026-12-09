// src/llvm/codegen_simd.rs — vektor SIMD di LLVM (`JRG_SIMD=1`): konstruktor, lajur, `==` (P3a), aritmetika pecahan,
// reduksi dan method (P3b). Nilainya `<N x T>`; aturan dan kalimat tiap lajur dari `crate::simd`, satu definisi dengan
// interpreter dan VM. Rancangannya di `dokumentasi/src/llvm/rencana-pecahan-simd.md` (P3).

use super::codegen::{Codegen, Val};
use super::codegen_konversi::{Cetak, PENANDA};
use super::types::{vektor_lajur, JrgType};
use crate::lexer::Span;
use crate::parser::{AssignOp, AssignStmt, Expr};
use crate::simd::{self, Isi, Jenis};

/// Nomor lajur yang ditulis: tetap (konstruktor) atau register `i64` (`v[i] = x`).
enum Ke { Tetap(usize), Jalan(String), Splat }

/// Tempat nomor lajur di kalimat yang dirakit saat jalan.
const TANDA_LAJUR: &str = "\u{E001}";

impl Codegen {
    /// `f32x4(..)` dst. — `None` kalau `nama` bukan konstruktor vektor (atau sakelarnya mati).
    pub(crate) fn coba_builtin_simd(&mut self, nama: &str, args: &[Expr], span: Span) -> Option<Result<Val, String>> {
        if !simd::simd_sungguhan() { return None; }
        // `m32x4(..)`: acuan menolak saat jalan dengan kalimat nama tak dikenal; argumen tidak dievaluasi di sana juga.
        if simd::SEMUA.iter().any(|(n, j)| *n == nama && j.isi == Isi::Penanda) {
            let m = crate::interpreter::pesan_nama_tak_dikenal(nama, None);
            let lama = self.span_kini;
            let mut sp = span;
            sp.hi = crate::lexer::BytePos(sp.lo.0 + nama.len() as u32);
            self.span_kini = Some(sp);
            let r = self.gagal_vektor(&m, JrgType::Unit);
            self.span_kini = lama;
            return Some(Ok(r));
        }
        if let Some(dasar) = nama.strip_suffix("::splat") {
            let (nm, jenis) = simd::SEMUA.iter().find(|(n, j)| *n == dasar && j.isi != Isi::Penanda)?;
            return Some(self.splat_vektor(nm, *jenis, args));
        }
        if let Some(dasar) = nama.strip_suffix("::from") {
            let (nm, jenis) = simd::SEMUA.iter().find(|(n, j)| *n == dasar && j.isi != Isi::Penanda)?;
            return Some(self.dari_vektor(nm, *jenis, args));
        }
        if let Some(dasar) = nama.strip_suffix("::load") {
            let (nm, jenis) = simd::SEMUA.iter().find(|(n, j)| *n == dasar && j.isi != Isi::Penanda)?;
            return Some(self.muat_vektor(nm, *jenis, args, span));
        }
        let (nm, jenis) = simd::SEMUA.iter().find(|(n, j)| *n == nama && j.isi != Isi::Penanda)?;
        Some(self.bangun_vektor(nm, *jenis, args, span))
    }

    fn bangun_vektor(&mut self, nama: &'static str, j: Jenis, args: &[Expr], span: Span) -> Result<Val, String> {
        let n = j.n as usize;
        if args.len() > n {
            return Err(super::galat::tandai(span, crate::interpreter::arity::pesan_kebanyakan(nama, n, args.len())));
        }
        if args.len() < n {
            return Err(super::galat::tandai(span,
                crate::interpreter::arity::pesan_kurang(nama, n, Some(n), args.len(), None)));
        }
        // Semua argumen dievaluasi dulu, baru lajurnya diperiksa berurutan — seperti pintu native acuan.
        let mut nilai = Vec::with_capacity(n);
        // Lajur bulat: literal dihitung di 128 bit, jadi `u64x2(18446744073709551615, 0)` sampai ke pemeriksa lajur.
        let harap = (j.isi != Isi::Pecahan).then_some(JrgType::I128);
        for a in args {
            let v = self.codegen_expr(a, harap.as_ref())?;
            if v.ty == JrgType::Any {
                return Err(super::galat::tandai(span,
                    "nilai bertag sebagai lajur vektor belum didukung backend LLVM".to_string()));
            }
            nilai.push(v);
        }
        let ty = JrgType::Vektor(nama);
        let lajur = vektor_lajur(nama);
        let mut acc = "poison".to_string();
        for (i, v) in nilai.iter().enumerate() {
            let x = self.isi_lajur(j, nama, &Ke::Tetap(i), v, &lajur);
            let r = self.fresh("vk.");
            self.emit(format!("{} = insertelement {} {}, {} {}, i64 {}", r, ty.llvm_ty(), acc, lajur.llvm_ty(), x, i));
            acc = r;
        }
        Ok(Val { text: acc, ty })
    }

    /// Satu argumen jadi isi lajur `i` (teks LLVM bertipe `lajur`), dengan aturan `simd::Lajur::tulis`.
    fn isi_lajur(&mut self, j: Jenis, nama: &str, ke: &Ke, v: &Val, lajur: &JrgType) -> String {
        match (&v.ty, j.isi) {
            (t, Isi::Pecahan) if t.is_int() => {
                let w = self.coerce_longgar(v, &JrgType::I128);
                let f = self.fresh("vkf.");
                self.emit(format!("{} = sitofp i128 {} to {}", f, w.text, lajur.llvm_ty()));
                let kembali = self.fresh("vkb.");
                let sufiks = if j.lebar == 32 { "f32" } else { "f64" };
                self.ensure_extern(&format!("declare i128 @llvm.fptosi.sat.i128.{0}({1})", sufiks, lajur.llvm_ty()),
                    &format!("llvm.fptosi.sat.i128.{}", sufiks));
                self.emit(format!("{} = call i128 @llvm.fptosi.sat.i128.{}({} {})", kembali, sufiks, lajur.llvm_ty(), f));
                let c = self.fresh("vkc.");
                self.emit(format!("{} = icmp ne i128 {}, {}", c, kembali, w.text));
                let apa = simd::apa_tak_tepat(PENANDA);
                self.gagal_bila(&c, |cg| cg.panik_lajur(nama, ke, &apa, Some(&w)));
                f
            }
            (t, Isi::Bulat | Isi::TakBertanda) if t.is_int() => {
                let w = self.coerce_longgar(v, &JrgType::I128);
                let (lo, hi): (i128, i128) = if j.isi == Isi::Bulat {
                    (-(1i128 << (j.lebar - 1)), (1i128 << (j.lebar - 1)) - 1)
                } else { (0, if j.lebar == 64 { u64::MAX as i128 } else { (1i128 << j.lebar) - 1 }) };
                let (a, b, c) = (self.fresh("vkl."), self.fresh("vkh."), self.fresh("vkc."));
                self.emit(format!("{} = icmp slt i128 {}, {}", a, w.text, lo));
                self.emit(format!("{} = icmp sgt i128 {}, {}", b, w.text, hi));
                self.emit(format!("{} = or i1 {}, {}", c, a, b));
                let apa = simd::apa_di_luar(j, PENANDA);
                self.gagal_bila(&c, |cg| cg.panik_lajur(nama, ke, &apa, Some(&w)));
                let r = self.fresh("vkt.");
                self.emit(format!("{} = trunc i128 {} to {}", r, w.text, lajur.llvm_ty()));
                r
            }
            (t, Isi::Pecahan) if t.is_float() => {
                if v.ty == *lajur { return v.text.clone(); }
                let r = self.fresh("vkp.");
                let op = if *lajur == JrgType::F32 { "fptrunc" } else { "fpext" };
                self.emit(format!("{} = {} {} {} to {}", r, op, v.ty.llvm_ty(), v.text, lajur.llvm_ty()));
                r
            }
            (JrgType::Bool, Isi::Penanda) => {
                let r = self.fresh("vkm.");
                self.emit(format!("{} = sext i1 {} to i{}", r, v.text, j.lebar));
                r
            }
            (t, Isi::Penanda) if t.is_int() => {
                self.panik_lajur(nama, ke, simd::APA_BILANGAN, None);
                let l = self.fresh_label("vk.mati.");
                self.start_block(l);
                "0".into()
            }
            (t, _) => {
                match t {
                    t if t.is_float() => self.panik_lajur(nama, ke, simd::APA_PECAHAN, None),
                    JrgType::Bool => self.panik_lajur(nama, ke, simd::APA_BOOL, None),
                    lain => self.panik(&format!("lajur vektor berisi angka, dapat `{}`", lain.nama_typeof())),
                }
                // Blok sesudah panik tidak tercapai; nilai tiruan menjaga IR tetap sah.
                let l = self.fresh_label("vk.mati.");
                self.start_block(l);
                if lajur.is_float() { "0.0".into() } else { "0".into() }
            }
        }
    }

    /// Gagal menulis lajur: kalimat `simd::pesan_lajur_salah`, nomor lajurnya tetap atau dibaca saat jalan, nilai yang
    /// ditolak (kalau ada) mengisi `PENANDA` di `apa`.
    fn panik_lajur(&mut self, nama: &str, ke: &Ke, apa: &str, nilai: Option<&Val>) {
        let k = match ke {
            Ke::Tetap(i) => {
                let p = simd::pesan_lajur_salah(nama, i, apa);
                match nilai { Some(w) => self.panik_sisip(&p, &Cetak::Bulat(w.clone())), None => self.panik(&p) }
                return;
            }
            Ke::Splat => {
                let p = simd::pesan_splat(nama, apa);
                match nilai { Some(w) => self.panik_sisip(&p, &Cetak::Bulat(w.clone())), None => self.panik(&p) }
                return;
            }
            Ke::Jalan(k) => k.clone(),
        };
        let p = simd::pesan_lajur_salah(nama, TANDA_LAJUR, apa);
        let (awal, sisa) = p.split_once(TANDA_LAJUR).unwrap_or((&p, ""));
        let (tengah, akhir) = match nilai { Some(_) => sisa.split_once(PENANDA).unwrap_or((sisa, "")), None => (sisa, "") };
        let a = self.intern_string(awal);
        let n = self.val_to_str(&Val { text: k, ty: JrgType::lebar_mesin() }).unwrap_or_else(|_| self.intern_string("?"));
        let t = self.intern_string(tengah);
        let depan = self.str_concat(&a, &n).and_then(|x| self.str_concat(&x, &t)).unwrap_or(a);
        let (dp, dl) = self.split_str(&depan);
        let b = self.intern_string(akhir);
        let (bp, bl) = self.split_str(&b);
        match nilai {
            Some(w) => {
                let (lo, hi) = self.split_i128(w);
                self.ensure_extern("declare void @jrg_panic_sisip_bulat(ptr, i64, i64, i64, i32, ptr, i64) cold noreturn",
                    "jrg_panic_sisip_bulat");
                self.emit(format!("call void @jrg_panic_sisip_bulat(ptr {}, i64 {}, i64 {}, i64 {}, i32 0, ptr {}, i64 {})",
                    dp, dl, lo, hi, bp, bl));
                self.terminate("unreachable".to_string());
            }
            None => {
                self.ensure_extern("declare void @jrg_panic(ptr, i64) cold nounwind noreturn", "jrg_panic");
                self.emit(format!("call void @jrg_panic(ptr {}, i64 {})", dp, dl));
                self.terminate("unreachable".to_string());
            }
        }
    }

    /// Lajur `i` sebagai nilai skalar program (lajur penanda jadi `bool`).
    fn ambil_lajur(&mut self, v: &Val, nama: &str, i: &str) -> Val {
        let j = Jenis::dari_nama(nama).expect("nama vektor terdaftar");
        let lajur = vektor_lajur(nama);
        let r = self.fresh("vl.");
        let mentah = if j.isi == Isi::Penanda { format!("i{}", j.lebar) } else { lajur.llvm_ty() };
        self.emit(format!("{} = extractelement {} {}, i64 {}", r, v.ty.llvm_ty(), v.text, i));
        if j.isi != Isi::Penanda { return Val { text: r, ty: lajur }; }
        let c = self.fresh("vlc.");
        self.emit(format!("{} = icmp ne {} {}, 0", c, mentah, r));
        self.from_i1(&c)
    }

    /// `f32x4(1.0, 2.0, 3.0, 4.0)`: nama jenis lalu tiap lajur dengan penampil skalarnya.
    pub(crate) fn tampilan_vektor(&mut self, v: &Val, nama: &'static str) -> Result<Val, String> {
        let n = Jenis::dari_nama(nama).map_or(0, |j| j.n as usize);
        let mut hasil = self.intern_string(&format!("{}(", nama));
        for i in 0..n {
            if i > 0 {
                let koma = self.intern_string(", ");
                hasil = self.str_concat(&hasil, &koma)?;
            }
            let x = self.ambil_lajur(v, nama, &i.to_string());
            let s = self.build_display_str(&x)?;
            hasil = self.str_concat(&hasil, &s)?;
        }
        let tutup = self.intern_string(")");
        self.str_concat(&hasil, &tutup)
    }

    /// `v[i]`: aturan indeks bahasa (negatif dari belakang), di luar jangkauan gagal dengan kalimat acuan.
    pub(crate) fn baca_lajur(&mut self, obj: &Expr, idx: &Expr, nama: &'static str, span: Span) -> Result<Val, String> {
        let v = self.codegen_expr(obj, None)?;
        self.baca_lajur_nilai(&v, idx, nama, span)
    }

    /// `v[i]` atas vektor yang sudah dihitung (juga yang dibaca dari tempatnya, `xs[1][2]`).
    pub(crate) fn baca_lajur_nilai(&mut self, v: &Val, idx: &Expr, nama: &'static str, span: Span) -> Result<Val, String> {
        let iv = self.indeks_bulat(idx, nama, span)?;
        let tertulis = match self.indeks_lebar.take() {
            Some((_, w)) => Val { text: w, ty: JrgType::I128 },
            None => iv.clone(),
        };
        let n = Jenis::dari_nama(nama).map_or(0, |j| j.n as usize);
        let k = self.nomor_lajur(&iv, &tertulis, nama, n);
        Ok(self.ambil_lajur(v, nama, &k))
    }

    /// Indeks lajur dengan aturan indeks bahasa (negatif dari belakang) sebagai register `i64` 0..n; di luar = gagal.
    /// Indeks di luar 64 bit sudah dijenuhkan `indeks_bulat`, jadi ikut gagal di sini; kalimatnya menyebut yang ditulis.
    fn nomor_lajur(&mut self, iv: &Val, tertulis: &Val, nama: &str, n: usize) -> String {
        let (neg, tambah, k, c) = (self.fresh("vin."), self.fresh("vit."), self.fresh("vik."), self.fresh("vic."));
        self.emit(format!("{} = icmp slt i64 {}, 0", neg, iv.text));
        self.emit(format!("{} = add i64 {}, {}", tambah, iv.text, n));
        self.emit(format!("{} = select i1 {}, i64 {}, i64 {}", k, neg, tambah, iv.text));
        self.emit(format!("{} = icmp uge i64 {}, {}", c, k, n));
        let pesan = simd::pesan_indeks_lajur(nama, n, PENANDA);
        self.gagal_bila(&c, |cg| cg.panik_sisip(&pesan, &Cetak::Bulat(tertulis.clone())));
        k
    }

    /// `v[i] = x` (juga `xs[0][1] = x`, `t.0[1] = x`): sisi kanan dulu, lalu tempat vektornya (lewat jalur tulis biasa,
    /// jadi penyangga bersama disalin dulu), indeks, aturan lajur `simd::Lajur::tulis`, lalu `insertelement`.
    pub(crate) fn tulis_lajur(&mut self, obj: &Expr, idx: &Expr, nilai: &Expr, nama: &'static str, span: Span)
        -> Result<(), String> {
        let j = Jenis::dari_nama(nama).expect("nama vektor terdaftar");
        let harap = (j.isi != Isi::Pecahan).then_some(JrgType::I128);
        let v = self.codegen_expr(nilai, harap.as_ref())?;
        if v.ty == JrgType::Any {
            return Err(super::galat::tandai(span, "nilai bertag sebagai lajur vektor belum didukung backend LLVM".to_string()));
        }
        // Galat sesudah sisi kanan menunjuk sasarannya (`a[1]`), seperti tulis indeks biasa.
        let lama = self.masuk_span(span);
        let r = self.tulis_lajur_tempat(obj, idx, v, nama, j, span);
        self.pulih_span(lama);
        r
    }

    fn tulis_lajur_tempat(&mut self, obj: &Expr, idx: &Expr, v: Val, nama: &'static str, j: Jenis, span: Span)
        -> Result<(), String> {
        let (tempat, ty) = self.tempat_tulis(obj)?;
        if ty != JrgType::Vektor(nama) {
            return Err(super::galat::tandai(span, format!("tempat `{}` bukan vektor `{}`", ty.display_name(), nama)));
        }
        let iv = self.indeks_bulat(idx, nama, span)?;
        let tertulis = match self.indeks_lebar.take() {
            Some((_, w)) => Val { text: w, ty: JrgType::I128 },
            None => iv.clone(),
        };
        let k = self.nomor_lajur(&iv, &tertulis, nama, j.n as usize);
        let lajur = vektor_lajur(nama);
        let x = self.isi_lajur(j, nama, &Ke::Jalan(k.clone()), &v, &lajur);
        let lama = self.load_place(&tempat, &ty);
        let r = self.fresh("vw.");
        self.emit(format!("{} = insertelement {} {}, {} {}, i64 {}", r, ty.llvm_ty(), lama.text, lajur.llvm_ty(), x, k));
        self.emit(format!("store {} {}, ptr {}", ty.llvm_ty(), r, tempat));
        Ok(())
    }

    /// Vektor sebagai larik `[N]T` lajurnya (penanda jadi `bool`).
    pub(crate) fn vektor_ke_larik(&mut self, v: &Val, nama: &'static str) -> Val {
        let n = Jenis::dari_nama(nama).map_or(0, |j| j.n as u64);
        let lajur = Jenis::dari_nama(nama).map_or(JrgType::Bool, |j| if j.isi == Isi::Penanda { JrgType::Bool }
            else { vektor_lajur(nama) });
        let ty = JrgType::Array(Box::new(lajur), n);
        let mut acc = "undef".to_string();
        for i in 0..n {
            let x = self.ambil_lajur(v, nama, &i.to_string());
            let r = self.fresh("vla.");
            self.emit(format!("{} = insertvalue {} {}, {} {}, {}", r, ty.llvm_ty(), acc, x.ty.llvm_ty(), x.text, i));
            acc = r;
        }
        Val { text: acc, ty }
    }

    /// Operator biner dengan vektor di salah satu sisi: `+ - * /` per lajur (P3b), `==`/`!=` (jenis lain atau bukan
    /// vektor = tidak sama); urutan belum ada — ditolak dengan kalimat acuan.
    pub(crate) fn op_vektor(&mut self, op: &crate::parser::BinaryOp, lv: &Val, rv: &Val, span: Span)
        -> Result<Val, String> {
        use crate::parser::BinaryOp;
        let (ki, ka) = (lv.ty.nama_typeof(), rv.ty.nama_typeof());
        use simd::OpBulat as O;
        let arit = match op {
            BinaryOp::Add => Some(O::Tambah), BinaryOp::Sub => Some(O::Kurang), BinaryOp::Mul => Some(O::Kali),
            BinaryOp::Div => Some(O::Bagi), BinaryOp::Rem => Some(O::Sisa), BinaryOp::BitAnd => Some(O::Dan),
            BinaryOp::BitOr => Some(O::Atau), BinaryOp::BitXor => Some(O::Xor), BinaryOp::Shl => Some(O::GeserKiri),
            BinaryOp::Shr => Some(O::GeserKanan), _ => None,
        };
        if let Some(o) = arit { return Ok(self.arit_vektor(o, lv, rv)); }
        let sama = match (op, &lv.ty) {
            (BinaryOp::Eq | BinaryOp::Ne, JrgType::Vektor(n)) if lv.ty == rv.ty => self.sama_vektor_i1(n, &lv.text, &rv.text),
            (BinaryOp::Eq | BinaryOp::Ne, _) => "false".to_string(),
            (BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge, _) =>
                return Err(super::galat::tandai(span, crate::interpreter::pesan_banding(&ki, &ka))),
            _ => return Err(super::galat::tandai(span, crate::interpreter::pesan_op_biner(
                crate::interpreter::operator::simbol_biner(op), &ki, &ka))),
        };
        if matches!(op, BinaryOp::Eq) { return Ok(self.from_i1(&sama)); }
        let r = self.fresh("vne.");
        self.emit(format!("{} = xor i1 {}, true", r, sama));
        Ok(self.from_i1(&r))
    }

    /// Gagal saat jalan dengan `pesan`; sesudahnya blok tak tercapai dengan nilai tiruan bertipe `ty`, jadi IR tetap sah.
    fn gagal_vektor(&mut self, pesan: &str, ty: JrgType) -> Val {
        self.panik(pesan);
        let l = self.fresh_label("vk.mati.");
        self.start_block(l);
        let text = match &ty {
            t if t.is_float() => "0.0".to_string(),
            t if t.is_int() || *t == JrgType::Bool => "0".to_string(),
            _ => "zeroinitializer".to_string(),
        };
        Val { text, ty }
    }

    /// Operand sebagai `<N x T>`: vektor apa adanya, skalar ditulis ke lajur 0 dengan aturan lajur lalu di-splat.
    fn sebar(&mut self, nama: &'static str, j: Jenis, v: &Val) -> String {
        if v.ty == JrgType::Vektor(nama) { return v.text.clone(); }
        let lajur = vektor_lajur(nama);
        let x = self.isi_lajur(j, nama, &Ke::Tetap(0), v, &lajur);
        let ty = super::types::vektor_llvm(nama);
        let (a, b) = (self.fresh("vsp."), self.fresh("vsp."));
        self.emit(format!("{} = insertelement {} poison, {} {}, i64 0", a, ty, lajur.llvm_ty(), x));
        self.emit(format!("{} = shufflevector {} {}, {} poison, <{} x i32> zeroinitializer", b, ty, a, ty, j.n));
        b
    }

    /// `a op b` per lajur (`simd::biner_bulat`): kalimat yang diputuskan jenisnya (beda jenis, operator yang bukan untuk
    /// lajur itu) diambil dari definisi acuan atas lajur berisi 1; skalar di-splat dan tiap lajur diperiksa saat jalan.
    /// Lajur `f32` langsung `fadd float`: lewat `f64` lalu dibulatkan memberi hasil yang sama untuk `+ - * /`.
    fn arit_vektor(&mut self, o: simd::OpBulat, lv: &Val, rv: &Val) -> Val {
        let nama = match (&lv.ty, &rv.ty) {
            (JrgType::Vektor(n), _) | (_, JrgType::Vektor(n)) => *n,
            _ => unreachable!("salah satu sisi vektor"),
        };
        let j = Jenis::dari_nama(nama).expect("nama vektor terdaftar");
        let ty = JrgType::Vektor(nama);
        let bilangan = |t: &JrgType| matches!(t, JrgType::Vektor(_)) || t.is_int() || t.is_float();
        if !bilangan(&lv.ty) || !bilangan(&rv.ty) {
            let p = crate::interpreter::pesan_op_biner(o.simbol(), &lv.ty.nama_typeof(), &rv.ty.nama_typeof());
            return self.gagal_vektor(&p, ty);
        }
        let (la, lb) = (lajur_satu(&lv.ty), lajur_satu(&rv.ty));
        if let Err(m) = simd::biner_bulat(o, operand_uji(&lv.ty, &la), operand_uji(&rv.ty, &lb)) {
            return self.gagal_vektor(&m, ty);
        }
        let (a, b) = (self.sebar(nama, j, lv), self.sebar(nama, j, rv));
        let vt = ty.llvm_ty();
        let r = self.fresh("va.");
        use simd::OpBulat as O;
        match (j.isi, o) {
            (Isi::Pecahan, _) => {
                let ins = match o { O::Tambah => "fadd", O::Kurang => "fsub", O::Kali => "fmul", _ => "fdiv" };
                self.emit(format!("{} = {} {} {}, {}", r, ins, vt, a, b));
            }
            (_, O::Dan | O::Atau | O::Xor) => {
                let ins = match o { O::Dan => "and", O::Atau => "or", _ => "xor" };
                self.emit(format!("{} = {} {} {}, {}", r, ins, vt, a, b));
            }
            _ => return self.bulat_vektor(o, nama, j, &a, &b),
        }
        Val { text: r, ty }
    }

    /// Lajur bulat berperiksa: luapan, bagi/sisa nol, geser di luar lebar dan `<<` yang membuang bit gagal menyebut
    /// lajur PERTAMA yang gagal — urutan yang sama dengan loop lajur acuan. Pembagi dan geseran diamankan dulu, jadi
    /// tidak ada operasi LLVM yang tak terdefinisi (`MIN % -1` = 0 seperti acuan).
    fn bulat_vektor(&mut self, o: simd::OpBulat, nama: &'static str, j: Jenis, a: &str, b: &str) -> Val {
        use simd::OpBulat as O;
        let ty = JrgType::Vektor(nama);
        let vt = ty.llvm_ty();
        let (n, el, bertanda) = (j.n as usize, format!("i{}", j.lebar), j.isi == Isi::Bulat);
        let vi1 = format!("<{} x i1>", n);
        let konst = |x: &str| format!("<{}>", vec![format!("{} {}", el, x); n].join(", "));
        let simbol = o.simbol();
        let r = self.fresh("vb.");
        match o {
            O::Tambah | O::Kurang | O::Kali => {
                let f = format!("llvm.{}{}.with.overflow.v{}i{}", if bertanda { "s" } else { "u" },
                    match o { O::Tambah => "add", O::Kurang => "sub", _ => "mul" }, n, j.lebar);
                self.ensure_extern(&format!("declare {{{}, {}}} @{}({}, {})", vt, vi1, f, vt, vt), &f);
                let (h, ov) = (self.fresh("vbh."), self.fresh("vbo."));
                self.emit(format!("{} = call {{{}, {}}} @{}({} {}, {} {})", h, vt, vi1, f, vt, a, vt, b));
                self.emit(format!("{} = extractvalue {{{}, {}}} {}, 0", r, vt, vi1, h));
                self.emit(format!("{} = extractvalue {{{}, {}}} {}, 1", ov, vt, vi1, h));
                self.gagal_lajur(&ov, n, |cg, k| {
                    let (p, q) = (cg.lajur_lebar(&vt, a, k, bertanda), cg.lajur_lebar(&vt, b, k, bertanda));
                    let t = simd::pesan_luber_lajur(j, TANDA[0], simbol, TANDA[1], TANDA[2]);
                    cg.panik_rakit(&t, &[cg_k(k), p, q]);
                });
            }
            O::Bagi | O::Sisa => {
                let nol = self.fresh("vbz.");
                self.emit(format!("{} = icmp eq {} {}, zeroinitializer", nol, vt, b));
                let mut aman = self.fresh("vbs.");
                self.emit(format!("{} = select {} {}, {} {}, {} {}", aman, vi1, nol, vt, konst("1"), vt, b));
                let mut gagal = nol.clone();
                if bertanda {
                    let (mn, m1, mm) = (self.fresh("vbm."), self.fresh("vbm."), self.fresh("vbm."));
                    let min = format!("-{}", 1u128 << (j.lebar - 1));
                    self.emit(format!("{} = icmp eq {} {}, {}", mn, vt, a, konst(&min)));
                    self.emit(format!("{} = icmp eq {} {}, {}", m1, vt, b, konst("-1")));
                    self.emit(format!("{} = and {} {}, {}", mm, vi1, mn, m1));
                    let a2 = self.fresh("vbs.");
                    self.emit(format!("{} = select {} {}, {} {}, {} {}", a2, vi1, mm, vt, konst("1"), vt, aman));
                    aman = a2;
                    if o == O::Bagi {
                        let g = self.fresh("vbg.");
                        self.emit(format!("{} = or {} {}, {}", g, vi1, nol, mm));
                        gagal = g;
                    }
                }
                self.gagal_lajur(&gagal, n, |cg, k| {
                    let (p, q) = (cg.lajur_lebar(&vt, a, k, bertanda), cg.lajur_lebar(&vt, b, k, bertanda));
                    let c = cg.fresh("vbc.");
                    cg.emit(format!("{} = icmp eq i128 {}, 0", c, q.text));
                    let (l_nol, l_luber) = (cg.fresh_label("vb.nol."), cg.fresh_label("vb.luber."));
                    cg.terminate(format!("br i1 {}, label %{}, label %{}", c, l_nol, l_luber));
                    cg.start_block(l_nol);
                    let t = simd::pesan_nol_lajur(j, TANDA[0], TANDA[1], o);
                    cg.panik_rakit(&t, &[cg_k(k), p.clone()]);
                    cg.start_block(l_luber);
                    let t = simd::pesan_luber_lajur(j, TANDA[0], simbol, TANDA[1], TANDA[2]);
                    cg.panik_rakit(&t, &[cg_k(k), p, q]);
                });
                let ins = match (o, bertanda) {
                    (O::Bagi, true) => "sdiv", (O::Bagi, false) => "udiv", (_, true) => "srem", _ => "urem",
                };
                self.emit(format!("{} = {} {} {}, {}", r, ins, vt, a, aman));
            }
            _ => {
                let buruk = self.fresh("vbr.");
                if bertanda {
                    let (neg, bsr) = (self.fresh("vbr."), self.fresh("vbr."));
                    self.emit(format!("{} = icmp slt {} {}, zeroinitializer", neg, vt, b));
                    self.emit(format!("{} = icmp sge {} {}, {}", bsr, vt, b, konst(&j.lebar.to_string())));
                    self.emit(format!("{} = or {} {}, {}", buruk, vi1, neg, bsr));
                } else {
                    self.emit(format!("{} = icmp uge {} {}, {}", buruk, vt, b, konst(&j.lebar.to_string())));
                }
                let qs = self.fresh("vbq.");
                self.emit(format!("{} = select {} {}, {} zeroinitializer, {} {}", qs, vi1, buruk, vt, vt, b));
                let kanan = if bertanda { "ashr" } else { "lshr" };
                let mut gagal = buruk.clone();
                if o == O::GeserKanan {
                    self.emit(format!("{} = {} {} {}, {}", r, kanan, vt, a, qs));
                } else {
                    let (balik, hilang, g) = (self.fresh("vbk."), self.fresh("vbk."), self.fresh("vbg."));
                    self.emit(format!("{} = shl {} {}, {}", r, vt, a, qs));
                    self.emit(format!("{} = {} {} {}, {}", balik, kanan, vt, r, qs));
                    self.emit(format!("{} = icmp ne {} {}, {}", hilang, vt, balik, a));
                    self.emit(format!("{} = or {} {}, {}", g, vi1, buruk, hilang));
                    gagal = g;
                }
                let buruk_k = buruk.clone();
                self.gagal_lajur(&gagal, n, |cg, k| {
                    let (p, q) = (cg.lajur_lebar(&vt, a, k, bertanda), cg.lajur_lebar(&vt, b, k, bertanda));
                    let c = cg.fresh("vbc.");
                    cg.emit(format!("{} = extractelement {} {}, i64 {}", c, vi1, buruk_k, k));
                    let (l_geser, l_buang) = (cg.fresh_label("vb.geser."), cg.fresh_label("vb.buang."));
                    cg.terminate(format!("br i1 {}, label %{}, label %{}", c, l_geser, l_buang));
                    cg.start_block(l_geser);
                    let t = simd::pesan_geser_lajur(j, TANDA[0], TANDA[1]);
                    cg.panik_rakit(&t, &[cg_k(k), q.clone()]);
                    cg.start_block(l_buang);
                    let t = simd::pesan_buang_lajur(j, TANDA[0], TANDA[1], TANDA[2]);
                    cg.panik_rakit(&t, &[cg_k(k), p, q]);
                });
            }
        }
        Val { text: r, ty }
    }

    /// Kalau ada lajur `gagal` yang benar: `f` dipanggil dengan nomor lajur pertama (`i64`) di blok dingin.
    fn gagal_lajur(&mut self, gagal: &str, n: usize, f: impl FnOnce(&mut Self, &str)) {
        let fr = format!("llvm.vector.reduce.or.v{}i1", n);
        self.ensure_extern(&format!("declare i1 @{}(<{} x i1>)", fr, n), &fr);
        let ada = self.fresh("vgl.");
        self.emit(format!("{} = call i1 @{}(<{} x i1> {})", ada, fr, n, gagal));
        let gagal = gagal.to_string();
        self.gagal_bila(&ada, |cg| {
            let (bit, lebar, k) = (cg.fresh("vgb."), cg.fresh("vgb."), cg.fresh("vgk."));
            cg.emit(format!("{} = bitcast <{} x i1> {} to i{}", bit, n, gagal, n));
            cg.emit(format!("{} = zext i{} {} to i64", lebar, n, bit));
            cg.ensure_extern("declare i64 @llvm.cttz.i64(i64, i1)", "llvm.cttz.i64");
            cg.emit(format!("{} = call i64 @llvm.cttz.i64(i64 {}, i1 true)", k, lebar));
            f(cg, &k);
        });
    }

    /// Lajur `k` dari `<N x iL>` sebagai `i128` (bertanda atau tidak, menurut jenisnya).
    fn lajur_lebar(&mut self, vt: &str, v: &str, k: &str, bertanda: bool) -> Val {
        let el = vt.trim_start_matches('<').split(" x ").nth(1).unwrap_or("i64").trim_end_matches('>').to_string();
        let (e, w) = (self.fresh("vle."), self.fresh("vlw."));
        self.emit(format!("{} = extractelement {} {}, i64 {}", e, vt, v, k));
        self.emit(format!("{} = {} {} {} to i128", w, if bertanda { "sext" } else { "zext" }, el, e));
        Val { text: w, ty: JrgType::I128 }
    }

    /// Gagal dengan kalimat `templat` yang `TANDA[i]`-nya diisi teks `nilai[i]` saat jalan.
    fn panik_rakit(&mut self, templat: &str, nilai: &[Val]) {
        let mut acc: Option<Val> = None;
        let mut sisa = templat;
        loop {
            let berikut = TANDA.iter().enumerate().filter_map(|(i, t)| sisa.find(t).map(|p| (p, i, t.len()))).min();
            let (teks, isi) = match berikut {
                Some((p, i, l)) => { let t = &sisa[..p]; sisa = &sisa[p + l..]; (t, Some(i)) }
                None => (sisa, None),
            };
            let bagian = self.intern_string(teks);
            acc = Some(match acc.take() { Some(a) => self.str_concat(&a, &bagian).unwrap_or(a), None => bagian });
            let Some(i) = isi else { break };
            let x = self.val_to_str(&nilai[i]).unwrap_or_else(|_| self.intern_string("?"));
            let a = acc.take().expect("diisi di atas");
            acc = Some(self.str_concat(&a, &x).unwrap_or(a));
        }
        let (p, l) = self.split_str(&acc.expect("diisi di atas"));
        self.ensure_extern("declare void @jrg_panic(ptr, i64) cold nounwind noreturn", "jrg_panic");
        self.emit(format!("call void @jrg_panic(ptr {}, i64 {})", p, l));
        self.terminate("unreachable".to_string());
    }

    /// `-v` per lajur (`simd::negasi`).
    pub(crate) fn negasi_vektor(&mut self, v: &Val, nama: &'static str) -> Val {
        let j = Jenis::dari_nama(nama).expect("nama vektor terdaftar");
        if let Err(m) = simd::negasi(&simd::Lajur::nol(j)) { return self.gagal_vektor(&m, v.ty.clone()); }
        if j.isi != simd::Isi::Pecahan { return self.satu_bulat(v, nama, j, "-"); }
        let r = self.fresh("vn.");
        self.emit(format!("{} = fneg {} {}", r, v.ty.llvm_ty(), v.text));
        Val { text: r, ty: v.ty.clone() }
    }

    /// `v.sum()`, `v.min(w)`, `v.lanes_lt(w)`, `m.select(a, b)`, … (`simd::metode`/`metode_p3c`): jenis argumen dulu
    /// (seperti pintu acuan), lalu kalimat yang diputuskan jenis dari definisi acuan atas lajur uji, lalu skalar di-splat
    /// dengan aturan lajur saat jalan.
    pub(crate) fn metode_vektor(&mut self, v: &Val, nama: &'static str, method: &str, args: &[Expr], _span: Span)
        -> Result<Val, String> {
        let j = Jenis::dari_nama(nama).expect("nama vektor terdaftar");
        let mut nilai = Vec::with_capacity(args.len());
        for a in args { nilai.push(self.codegen_expr(a, None)?); }
        let pilih_jenis = nilai.iter().find_map(|x| match &x.ty { JrgType::Vektor(m) => Some(*m), _ => None });
        let hasil_ty = tipe_metode_vektor(nama, method, pilih_jenis).unwrap_or(JrgType::Vektor(nama));
        for x in &nilai {
            match &x.ty {
                t if matches!(t, JrgType::Vektor(_)) || t.is_int() || t.is_float() || *t == JrgType::Bool => {}
                lain => return Ok(self.gagal_vektor(
                    &format!("lajur vektor berisi angka, dapat `{}`", lain.nama_typeof()), hasil_ty)),
            }
        }
        // Argumen vektor diwakili lajur uji JENISNYA SENDIRI, jadi kalimat acuan untuk vektor jenis lain ikut terbawa.
        let uji = lajur_satu(&JrgType::Vektor(nama)).expect("nama vektor terdaftar");
        let uji_arg: Vec<Option<simd::Lajur>> = nilai.iter().map(|x| lajur_satu(&x.ty)).collect();
        let ops: Vec<simd::Operand> = nilai.iter().zip(&uji_arg).map(|(x, l)| operand_uji(&x.ty, l)).collect();
        let cek = if simd::METODE_P3C.contains(&method) { simd::metode_p3c(method, &uji, &ops) }
            else { simd::metode(method, &uji, &ops) };
        if let Some(Err(m)) = cek { return Ok(self.gagal_vektor(&m, hasil_ty)); }
        if simd::METODE_P3C.contains(&method) { return Ok(self.metode_p3c(v, nama, j, method, &nilai, hasil_ty)); }
        if j.isi != simd::Isi::Pecahan { return Ok(self.metode_bulat(v, nama, j, method, &nilai, hasil_ty)); }
        let vt = super::types::vektor_llvm(nama);
        let lt = vektor_lajur(nama).llvm_ty();
        let intrinsik = |cg: &mut Self, f: &str, n: usize| -> String {
            let nm = format!("llvm.{}.v{}f{}", f, j.n, j.lebar);
            let par = vec![vt.clone(); n].join(", ");
            cg.ensure_extern(&format!("declare {} @{}({})", vt, nm, par), &nm);
            nm
        };
        let r = self.fresh("vm.");
        match method {
            "sum" | "min_lane" | "max_lane" => {
                // Separuh-lipat: lajur `i` digabung dengan `i + N/2^k`, tiap langkah di lebar lajurnya sendiri.
                let (mut cur, mut n) = (v.text.clone(), j.n as usize);
                while n > 1 {
                    let h = n / 2;
                    let masker = |r: std::ops::Range<usize>| r.map(|i| format!("i32 {}", i)).collect::<Vec<_>>().join(", ");
                    let (lo, hi, g) = (self.fresh("vrl."), self.fresh("vrh."), self.fresh("vrg."));
                    let src = format!("<{} x {}>", n, lt);
                    self.emit(format!("{} = shufflevector {} {}, {} poison, <{} x i32> <{}>", lo, src, cur, src, h, masker(0..h)));
                    self.emit(format!("{} = shufflevector {} {}, {} poison, <{} x i32> <{}>", hi, src, cur, src, h, masker(h..n)));
                    let dst = format!("<{} x {}>", h, lt);
                    if method == "sum" {
                        self.emit(format!("{} = fadd {} {}, {}", g, dst, lo, hi));
                    } else {
                        let c = self.fresh("vrc.");
                        let pred = if method == "min_lane" { "olt" } else { "ogt" };
                        self.emit(format!("{} = fcmp {} {} {}, {}", c, pred, dst, lo, hi));
                        self.emit(format!("{} = select <{} x i1> {}, {} {}, {} {}", g, h, c, dst, lo, dst, hi));
                    }
                    cur = g;
                    n = h;
                }
                self.emit(format!("{} = extractelement <1 x {}> {}, i64 0", r, lt, cur));
            }
            "abs" | "sqrt" => {
                let f = intrinsik(self, if method == "abs" { "fabs" } else { "sqrt" }, 1);
                self.emit(format!("{} = call {} @{}({} {})", r, vt, f, vt, v.text));
            }
            "min" | "max" => {
                // Aturan `math::min`/`max` skalar acuan: `a < b ? a : b` — NaN di pembanding mengambil kanan.
                let w = self.sebar(nama, j, &nilai[0]);
                let c = self.fresh("vmc.");
                self.emit(format!("{} = fcmp {} {} {}, {}", c, if method == "min" { "olt" } else { "ogt" }, vt, v.text, w));
                self.emit(format!("{} = select <{} x i1> {}, {} {}, {} {}", r, j.n, c, vt, v.text, vt, w));
            }
            _ => {
                let (a, b) = (self.sebar(nama, j, &nilai[0]), self.sebar(nama, j, &nilai[1]));
                let f = intrinsik(self, "fma", 3);
                self.emit(format!("{} = call {} @{}({} {}, {} {}, {} {})", r, vt, f, vt, v.text, vt, a, vt, b));
            }
        }
        Ok(Val { text: r, ty: hasil_ty })
    }

    /// `T::load(xs, i)` (`stdlib::simd::muat`): satu pemeriksaan rentang `i..i+N`, lalu satu `load <N x T>` kalau elemen
    /// larik sejenis lajurnya; selain itu per lajur lewat `isi_lajur` (aturan `Lajur::tulis` yang sama dengan konstruktor).
    fn muat_vektor(&mut self, nama: &'static str, j: Jenis, args: &[Expr], span: Span) -> Result<Val, String> {
        let apa = format!("{}::load", nama);
        let ty = JrgType::Vektor(nama);
        let mut nilai = Vec::with_capacity(args.len());
        for a in args { nilai.push(self.codegen_expr(a, None)?); }
        if nilai.len() != 2 {
            let m = crate::interpreter::arity::pesan_kurang(&apa, 2, Some(2), nilai.len(), None);
            return Ok(self.gagal_vektor(&m, ty));
        }
        let Some((p, _)) = self.rentang_larik(&apa, j, &nilai[0], &nilai[1], span)? else { return Ok(self.gagal_kosong(ty)) };
        let e = self.elemen_larik(&nilai[0].ty).expect("diperiksa rentang_larik");
        let lajur = vektor_lajur(nama);
        if e == lajur {
            let r = self.fresh("vld.");
            self.emit(format!("{} = load {}, ptr {}, align {}", r, ty.llvm_ty(), p, self.types.alignof(&e)));
            return Ok(Val { text: r, ty });
        }
        let mut acc = "poison".to_string();
        for k in 0..j.n as usize {
            let (q, x) = (self.fresh("vlq."), self.fresh("vlx."));
            self.emit(format!("{} = getelementptr {}, ptr {}, i64 {}", q, e.llvm_ty(), p, k));
            self.emit(format!("{} = load {}, ptr {}", x, e.llvm_ty(), q));
            let isi = self.isi_lajur(j, nama, &Ke::Tetap(k), &Val { text: x, ty: e.clone() }, &lajur);
            let r = self.fresh("vk.");
            self.emit(format!("{} = insertelement {} {}, {} {}, i64 {}", r, ty.llvm_ty(), acc, lajur.llvm_ty(), isi, k));
            acc = r;
        }
        Ok(Val { text: acc, ty })
    }

    /// `T::splat(x)` (`simd::splat`): isi satu lajur dengan aturan konstruktor, lalu disebar ke semua lajur.
    fn splat_vektor(&mut self, nama: &'static str, j: Jenis, args: &[Expr]) -> Result<Val, String> {
        let ty = JrgType::Vektor(nama);
        let mut nilai = Vec::with_capacity(args.len());
        let harap = (j.isi != Isi::Pecahan).then_some(JrgType::I128);
        for a in args { nilai.push(self.codegen_expr(a, harap.as_ref())?); }
        if nilai.len() != 1 {
            let m = crate::interpreter::arity::pesan_kurang(&format!("{}::splat", nama), 1, Some(1), nilai.len(), None);
            return Ok(self.gagal_vektor(&m, ty));
        }
        let lajur = vektor_lajur(nama);
        let x = self.isi_lajur(j, nama, &Ke::Splat, &nilai[0], &lajur);
        let (s, r) = (self.fresh("vsp."), self.fresh("vsp."));
        self.emit(format!("{} = insertelement {} poison, {} {}, i64 0", s, ty.llvm_ty(), lajur.llvm_ty(), x));
        self.emit(format!("{} = shufflevector {} {}, {} poison, <{} x i32> zeroinitializer", r, ty.llvm_ty(), s, ty.llvm_ty(), j.n));
        Ok(Val { text: r, ty })
    }

    /// `U::from(v)` (`simd::dari`): tiap lajur lewat aturan skalar `x as T` — pecahan dipotong lalu diperiksa
    /// (`konversi::float_ke_bulat`), bulat diperiksa muat (`cek_muat`), ke pecahan dibulatkan/dilebarkan.
    fn dari_vektor(&mut self, nama: &'static str, j: Jenis, args: &[Expr]) -> Result<Val, String> {
        use crate::interpreter::konversi as kv;
        let ty = JrgType::Vektor(nama);
        let apa = format!("{}::from", nama);
        let mut nilai = Vec::with_capacity(args.len());
        for a in args { nilai.push(self.codegen_expr(a, None)?); }
        if nilai.len() != 1 {
            return Ok(self.gagal_vektor(&crate::interpreter::arity::pesan_kurang(&apa, 1, Some(1), nilai.len(), None), ty));
        }
        let v = nilai.remove(0);
        let JrgType::Vektor(asal) = v.ty else {
            return Ok(self.gagal_vektor(&format!("`{}`: butuh vektor, dapat `{}`", apa, v.ty.nama_typeof()), ty));
        };
        let ja = Jenis::dari_nama(asal).expect("nama vektor terdaftar");
        if let Err(m) = simd::dari(j, &simd::Lajur::nol(ja)) { return Ok(self.gagal_vektor(&m, ty)); }
        let (vta, vt) = (super::types::vektor_llvm(asal), super::types::vektor_llvm(nama));
        let la = vektor_lajur(asal);
        let n = j.n as usize;
        let r = self.fresh("vdr.");
        if j.isi == Isi::Pecahan {
            let op = match (ja.isi, ja.lebar.cmp(&j.lebar)) {
                (Isi::Pecahan, std::cmp::Ordering::Equal) => return Ok(Val { text: v.text, ty }),
                (Isi::Pecahan, std::cmp::Ordering::Less) => "fpext",
                (Isi::Pecahan, _) => "fptrunc",
                (Isi::Bulat, _) => "sitofp",
                _ => "uitofp",
            };
            self.emit(format!("{} = {} {} {} to {}", r, op, vta, v.text, vt));
            return Ok(Val { text: r, ty });
        }
        let (nama_s, lebar) = lebar_skalar(j);
        let bertanda = j.isi == Isi::Bulat;
        let f64k = |x: f64| format!("0x{:016X}", x.to_bits());
        let konst = |t: &str, x: &str| format!("<{}>", vec![format!("{} {}", t, x); n].join(", "));
        if ja.isi == Isi::Pecahan {
            // Dipotong dulu, lalu `lo <= t < hi` (NaN gagal di bandingan berurut).
            let suf = format!("v{}f{}", n, ja.lebar);
            self.ensure_extern(&format!("declare {} @llvm.trunc.{}({})", vta, suf, vta), &format!("llvm.trunc.{}", suf));
            let t = self.fresh("vdt.");
            self.emit(format!("{} = call {} @llvm.trunc.{}({} {})", t, vta, suf, vta, v.text));
            let (lo, hi) = if bertanda { (-(2f64.powi(j.lebar as i32 - 1)), 2f64.powi(j.lebar as i32 - 1)) }
                else { (0.0, 2f64.powi(j.lebar as i32)) };
            let (a, b, ok, gagal) = (self.fresh("vda."), self.fresh("vdb."), self.fresh("vdo."), self.fresh("vdg."));
            self.emit(format!("{} = fcmp oge {} {}, {}", a, vta, t, konst(la.llvm_ty().as_str(), &f64k(lo))));
            self.emit(format!("{} = fcmp olt {} {}, {}", b, vta, t, konst(la.llvm_ty().as_str(), &f64k(hi))));
            self.emit(format!("{} = and <{} x i1> {}, {}", ok, n, a, b));
            self.emit(format!("{} = xor <{} x i1> {}, {}", gagal, n, ok, konst("i1", "true")));
            let (vtak, vk, tk, lak) = (vta.clone(), v.text.clone(), t.clone(), la.clone());
            self.gagal_lajur(&gagal, n, |cg, k| {
                let (x, d, tt, td) = (cg.fresh("vdx."), cg.fresh("vdd."), cg.fresh("vdy."), cg.fresh("vdz."));
                cg.emit(format!("{} = extractelement {} {}, i64 {}", x, vtak, vk, k));
                cg.emit(format!("{} = extractelement {} {}, i64 {}", tt, vtak, tk, k));
                if lak == JrgType::F32 {
                    cg.emit(format!("{} = fpext float {} to double", d, x));
                    cg.emit(format!("{} = fpext float {} to double", td, tt));
                } else {
                    cg.emit(format!("{} = fadd double {}, 0.0", d, x));
                    cg.emit(format!("{} = fadd double {}, 0.0", td, tt));
                }
                let kv_ = Val { text: k.to_string(), ty: JrgType::lebar_mesin() };
                let dv = Val { text: d.clone(), ty: JrgType::pecahan_bawaan() };
                let pesan = |sebab: String| simd::pesan_dari_lajur(j, TANDA[0], sebab);
                let kasus: [(String, String); 4] = [
                    (format!("fcmp uno double {}, {}", d, d), pesan(kv::pesan_nan(nama_s))),
                    (format!("fcmp oeq double {}, {}", d, f64k(f64::INFINITY)), pesan(kv::pesan_tak_hingga(TANDA[1], nama_s))),
                    (format!("fcmp oeq double {}, {}", d, f64k(f64::NEG_INFINITY)), pesan(kv::pesan_tak_hingga(TANDA[1], nama_s))),
                    (format!("fcmp olt double {}, 0.0", td), pesan(kv::pesan_tak_muat(TANDA[1], nama_s, lebar, true))),
                ];
                // Di luar 128 bit cuma mungkin di atas jangkauan lajur, jadi diperiksa sebelum "tidak muat".
                let luar = format!("fcmp oge double {}, {}", td, f64k(170141183460469231731687303715884105727.0));
                let luar_bawah = format!("fcmp olt double {}, {}", td, f64k(-170141183460469231731687303715884105728.0));
                let mut daftar: Vec<(String, String)> = kasus[..3].to_vec();
                daftar.push((luar, pesan(kv::pesan_luar_128(TANDA[1], nama_s))));
                daftar.push((luar_bawah, pesan(kv::pesan_luar_128(TANDA[1], nama_s))));
                daftar.push(kasus[3].clone());
                for (uji, templat) in daftar {
                    let (c, ya, tidak) = (cg.fresh("vdc."), cg.fresh_label("vd.ya."), cg.fresh_label("vd.lain."));
                    cg.emit(format!("{} = {}", c, uji));
                    cg.terminate(format!("br i1 {}, label %{}, label %{}", c, ya, tidak));
                    cg.start_block(ya);
                    cg.panik_rakit(&templat, &[kv_.clone(), dv.clone()]);
                    cg.start_block(tidak);
                }
                cg.panik_rakit(&pesan(kv::pesan_tak_muat(TANDA[1], nama_s, lebar, false)), &[kv_, dv]);
            });
            self.emit(format!("{} = {} {} {} to {}", r, if bertanda { "fptosi" } else { "fptoui" }, vta, t, vt));
            return Ok(Val { text: r, ty });
        }
        // Bulat ke bulat: lebarkan ke 128 bit per lajur, periksa jangkauan sasaran.
        let (lo, hi): (i128, i128) = if bertanda { (-(1i128 << (j.lebar - 1)), (1i128 << (j.lebar - 1)) - 1) }
            else { (0, if j.lebar == 64 { u64::MAX as i128 } else { (1i128 << j.lebar) - 1 }) };
        let asal_bertanda = ja.isi == Isi::Bulat;
        let (w, a, b, gagal) = (self.fresh("vdw."), self.fresh("vda."), self.fresh("vdb."), self.fresh("vdg."));
        self.emit(format!("{} = {} {} {} to <{} x i128>", w, if asal_bertanda { "sext" } else { "zext" }, vta, v.text, n));
        self.emit(format!("{} = icmp slt <{} x i128> {}, {}", a, n, w, konst("i128", &lo.to_string())));
        self.emit(format!("{} = icmp sgt <{} x i128> {}, {}", b, n, w, konst("i128", &hi.to_string())));
        self.emit(format!("{} = or <{} x i1> {}, {}", gagal, n, a, b));
        let (vtak, vk) = (vta.clone(), v.text.clone());
        self.gagal_lajur(&gagal, n, |cg, k| {
            let x = cg.lajur_lebar(&vtak, &vk, k, asal_bertanda);
            let kv_ = Val { text: k.to_string(), ty: JrgType::lebar_mesin() };
            let pesan = |neg: bool| simd::pesan_dari_lajur(j, TANDA[0], kv::pesan_tak_muat(TANDA[1], nama_s, lebar, neg));
            let (c, ya, tidak) = (cg.fresh("vdc."), cg.fresh_label("vd.ya."), cg.fresh_label("vd.lain."));
            cg.emit(format!("{} = icmp slt i128 {}, 0", c, x.text));
            cg.terminate(format!("br i1 {}, label %{}, label %{}", c, ya, tidak));
            cg.start_block(ya);
            cg.panik_rakit(&pesan(true), &[kv_.clone(), x.clone()]);
            cg.start_block(tidak);
            cg.panik_rakit(&pesan(false), &[kv_, x]);
        });
        let op = match ja.lebar.cmp(&j.lebar) {
            std::cmp::Ordering::Equal => return Ok(Val { text: v.text, ty }),
            std::cmp::Ordering::Greater => "trunc",
            _ if asal_bertanda => "sext",
            _ => "zext",
        };
        self.emit(format!("{} = {} {} {} to {}", r, op, vta, v.text, vt));
        Ok(Val { text: r, ty })
    }

    /// `v.shuffle(idx)` (`simd::shuffle`): indeks literal → satu `shufflevector`; selain itu per lajur, indeks diperiksa
    /// saat jalan lalu `extractelement`.
    fn acak_vektor(&mut self, v: &Val, nama: &'static str, j: Jenis, arg: &Expr, idx: &Val) -> Val {
        let ty = v.ty.clone();
        let apa = format!("{}.shuffle", nama);
        let n = j.n as usize;
        let tetap: Option<Vec<i128>> = match arg {
            Expr::Array { elems, .. } => elems.iter().map(literal_bulat).collect(),
            _ => None,
        };
        if let Some(ix) = tetap {
            if let Err(m) = simd::shuffle(&simd::Lajur::nol(j), &ix) { return self.gagal_vektor(&m, ty); }
            let r = self.fresh("vsh.");
            let m = ix.iter().map(|i| format!("i32 {}", i)).collect::<Vec<_>>().join(", ");
            self.emit(format!("{} = shufflevector {} {}, {} poison, <{} x i32> <{}>", r, ty.llvm_ty(), v.text, ty.llvm_ty(), n, m));
            return Val { text: r, ty };
        }
        let Some(e) = self.elemen_larik(&idx.ty) else {
            return self.gagal_vektor(&format!("`{}`: butuh larik indeks, dapat `{}`", apa, idx.ty.nama_typeof()), ty);
        };
        let (data, len) = self.bagian_koleksi_pub(idx, &e);
        if !e.is_int() {
            // Elemen bukan `int`: larik kosong gagal di jumlah, selain itu di elemen ke-0 (urutan acuan).
            let kosong = self.fresh("vsk.");
            self.emit(format!("{} = icmp eq i64 {}, 0", kosong, len));
            let t = simd::pesan_shuffle_jumlah(j, 0);
            self.gagal_bila(&kosong, |cg| cg.panik(&t));
            return self.gagal_vektor(&format!("`{}`: indeks ke-0 harus `int`, dapat `{}`", apa, e.nama_typeof()), ty);
        }
        let beda = self.fresh("vsj.");
        self.emit(format!("{} = icmp ne i64 {}, {}", beda, len, n));
        let lv = Val { text: len.clone(), ty: JrgType::lebar_mesin() };
        self.gagal_bila(&beda, |cg| cg.panik_rakit(&simd::pesan_shuffle_jumlah(j, TANDA[0]), &[lv]));
        let mut acc = "poison".to_string();
        let lajur = vektor_lajur(nama);
        for k in 0..n {
            let (q, x) = (self.fresh("vsq."), self.fresh("vsx."));
            self.emit(format!("{} = getelementptr {}, ptr {}, i64 {}", q, e.llvm_ty(), data, k));
            self.emit(format!("{} = load {}, ptr {}", x, e.llvm_ty(), q));
            let xv = self.coerce_longgar(&Val { text: x, ty: e.clone() }, &JrgType::I128);
            let (a, b, c) = (self.fresh("vsa."), self.fresh("vsb."), self.fresh("vsc."));
            self.emit(format!("{} = icmp slt i128 {}, 0", a, xv.text));
            self.emit(format!("{} = icmp sge i128 {}, {}", b, xv.text, n));
            self.emit(format!("{} = or i1 {}, {}", c, a, b));
            let t = simd::pesan_shuffle_rentang(j, k, TANDA[0]);
            let xc = xv.clone();
            self.gagal_bila(&c, |cg| cg.panik_rakit(&t, &[xc]));
            let (i64v, el, r) = (self.fresh("vsi."), self.fresh("vse."), self.fresh("vsr."));
            self.emit(format!("{} = trunc i128 {} to i64", i64v, xv.text));
            self.emit(format!("{} = extractelement {} {}, i64 {}", el, ty.llvm_ty(), v.text, i64v));
            self.emit(format!("{} = insertelement {} {}, {} {}, i64 {}", r, ty.llvm_ty(), acc, lajur.llvm_ty(), el, k));
            acc = r;
        }
        Val { text: acc, ty }
    }

    /// Jenis elemen larik (slice atau larik tetap), `None` kalau bukan larik.
    fn elemen_larik(&self, t: &JrgType) -> Option<JrgType> {
        match t { JrgType::Slice(e) | JrgType::Array(e, _) => Some((**e).clone()), _ => None }
    }

    /// Nilai tiruan sesudah panik (blok mati).
    fn gagal_kosong(&mut self, ty: JrgType) -> Val {
        let l = self.fresh_label("vm.mati.");
        self.start_block(l);
        let text = if ty.is_float() { "0.0" } else if ty.is_int() || ty == JrgType::Bool { "0" } else { "zeroinitializer" };
        Val { text: text.into(), ty }
    }

    /// Pemeriksaan `load`/`store` bersama: larik, indeks `int`, rentang (`simd::rentang_muat`). Menjawab penunjuk ke
    /// elemen ke-`i` dan `i` (`i64`); `None` kalau yang statis sudah gagal (panik dipancarkan, blok sesudahnya mati).
    fn rentang_larik(&mut self, apa: &str, j: Jenis, xs: &Val, i: &Val, span: Span) -> Result<Option<(String, String)>, String> {
        let Some(e) = self.elemen_larik(&xs.ty) else {
            self.panik(&format!("`{}`: butuh larik, dapat `{}`", apa, xs.ty.nama_typeof()));
            return Ok(None);
        };
        if e == JrgType::Any {
            return Err(super::galat::tandai(span, format!(
                "`{}` atas larik bertag (elemen campur) belum didukung backend LLVM — larik sejenis jalan", apa)));
        }
        if !i.ty.is_int() {
            self.panik(&format!("`{}`: indeks harus `int`, dapat `{}`", apa, i.ty.nama_typeof()));
            return Ok(None);
        }
        let (data, len) = self.bagian_koleksi_pub(xs, &e);
        let iw = self.coerce_longgar(i, &JrgType::I128);
        let (neg, l128, akhir, lewat) = (self.fresh("vrn."), self.fresh("vrl."), self.fresh("vra."), self.fresh("vrx."));
        self.emit(format!("{} = icmp slt i128 {}, 0", neg, iw.text));
        let n = j.n;
        let (apa_s, it) = (apa.to_string(), iw.clone());
        self.gagal_bila(&neg, |cg| {
            let t = simd::pesan_muat_negatif(&apa_s, TANDA[0], n);
            cg.panik_rakit(&t, &[it.clone(), it.clone(), it]);
        });
        self.emit(format!("{} = zext i64 {} to i128", l128, len));
        self.emit(format!("{} = add i128 {}, {}", akhir, iw.text, n));
        self.emit(format!("{} = icmp sgt i128 {}, {}", lewat, akhir, l128));
        let (apa_s, it) = (apa.to_string(), iw.clone());
        let (av, lv) = (Val { text: akhir, ty: JrgType::I128 }, Val { text: l128, ty: JrgType::I128 });
        self.gagal_bila(&lewat, |cg| {
            let t = simd::pesan_muat_rentang(&apa_s, TANDA[0], TANDA[1], TANDA[2]);
            cg.panik_rakit(&t, &[it, av, lv]);
        });
        let (i64v, p) = (self.fresh("vri."), self.fresh("vrp."));
        self.emit(format!("{} = trunc i128 {} to i64", i64v, iw.text));
        self.emit(format!("{} = getelementptr {}, ptr {}, i64 {}", p, e.llvm_ty(), data, i64v));
        Ok(Some((p, i64v)))
    }

    /// `v.to_array()`: larik lajurnya — bulat sempit jadi `int`, `u64` tetap tak bertanda, penanda jadi `bool`.
    fn ke_larik(&mut self, v: &Val, nama: &'static str, j: Jenis) -> Val {
        let lajur = vektor_lajur(nama);
        let Some(JrgType::Slice(elem)) = tipe_metode_vektor(nama, "to_array", None) else { unreachable!() };
        let elem = *elem;
        let n = j.n as usize;
        let buf = self.buffer_baru(&n.to_string(), &elem);
        let el = format!("i{}", j.lebar);
        for k in 0..n {
            let x = self.fresh("vta.");
            self.emit(format!("{} = extractelement {} {}, i64 {}", x, v.ty.llvm_ty(), v.text, k));
            let y = match (&lajur, &elem) {
                (JrgType::Bool, _) => {
                    let c = self.fresh("vtb.");
                    self.emit(format!("{} = icmp ne {} {}, 0", c, el, x));
                    self.from_i1(&c).text
                }
                (a, b) if a == b => x,
                _ => {
                    let w = self.fresh("vtw.");
                    let ext = if j.isi == Isi::Bulat { "sext" } else { "zext" };
                    self.emit(format!("{} = {} {} {} to {}", w, ext, el, x, elem.llvm_ty()));
                    w
                }
            };
            let q = self.fresh("vtq.");
            self.emit(format!("{} = getelementptr {}, ptr {}, i64 {}", q, elem.llvm_ty(), buf, k));
            self.emit(format!("store {} {}, ptr {}", elem.llvm_ty(), y, q));
        }
        self.rakit_slice(&buf, &n.to_string(), &elem)
    }

    /// `v.store(xs, i)` ditulis ke tempat `sasaran` (lokal yang memegang larik): rentang dan golongan diperiksa untuk
    /// semua lajur dulu (`simd::nilai_simpan`), lalu `sasaran[i + k] = lajur k` lewat penugasan biasa.
    pub(crate) fn simpan_vektor(&mut self, v: &Val, nama: &'static str, sasaran: &Expr, xs: &Val, i: &Val, span: Span)
        -> Result<bool, String> {
        let j = Jenis::dari_nama(nama).expect("nama vektor terdaftar");
        let apa = format!("{}.store", nama);
        if j.isi == Isi::Penanda {
            self.panik(&format!("`store` atas penanda `{}`", nama));
            return Ok(false);
        }
        let Some((_, i64v)) = self.rentang_larik(&apa, j, xs, i, span)? else { return Ok(false) };
        let e = self.elemen_larik(&xs.ty).expect("diperiksa rentang_larik");
        let lajur = vektor_lajur(nama);
        let cocok = match (j.isi, &e) {
            (Isi::Bulat | Isi::TakBertanda, t) => t.is_int(),
            (_, t) if t.is_float() => *t != JrgType::F32 || j.lebar == 32,
            _ => false,
        };
        // Lajur `u64` ke elemen `int` 64 bit: lajur di atas 2^63 tidak muat — celah yang ditolak keras, bukan dibungkus.
        if cocok && lajur == JrgType::U64 && e != JrgType::U64 {
            return Err(super::galat::tandai(span, format!(
                "`{}` ke larik `{}` belum didukung backend LLVM (lajur `u64` di atas 2^63 tidak muat di `int` 64 bit)",
                apa, e.nama_typeof())));
        }
        if !cocok {
            let t = simd::pesan_simpan_golongan(&apa, TANDA[0], &e.nama_typeof(), j);
            let iv = Val { text: i64v.clone(), ty: JrgType::lebar_mesin() };
            self.panik_rakit(&t, &[iv.clone(), iv.clone(), iv]);
            let l = self.fresh_label("vs.mati.");
            self.start_block(l);
            return Ok(false);
        }
        for k in 0..j.n as usize {
            let x = self.fresh("vsx.");
            self.emit(format!("{} = extractelement {} {}, i64 {}", x, v.ty.llvm_ty(), v.text, k));
            let lv = Val { text: x, ty: lajur.clone() };
            let isi = if lajur == e { lv } else { self.coerce_longgar(&lv, &e) };
            let idx = self.fresh("vsi.");
            self.emit(format!("{} = add i64 {}, {}", idx, i64v, k));
            let it = self.spill_to_place(&Val { text: idx, ty: JrgType::int_bawaan() });
            let ie = self.lokal_sementara(it, JrgType::int_bawaan(), span);
            let xt = self.spill_to_place(&isi);
            let xe = self.lokal_sementara(xt, e.clone(), span);
            let a = AssignStmt { targets: vec![Expr::Index { obj: Box::new(sasaran.clone()), idx: Box::new(ie), span }],
                op: AssignOp::Eq, values: vec![xe], span, bentuk_f32: std::sync::OnceLock::new() };
            self.codegen_assign(&a)?;
        }
        Ok(true)
    }

    /// `v.to_array()` / `v.store(xs, i)` di posisi selain `xs = v.store(xs, i)`: larik disalin dulu (nilai tidak pernah
    /// alias), lalu ditulis lewat `simpan_vektor`.
    pub(crate) fn metode_larik_vektor(&mut self, v: &Val, nama: &'static str, method: &str, args: &[Expr], span: Span)
        -> Result<Val, String> {
        let j = Jenis::dari_nama(nama).expect("nama vektor terdaftar");
        let mut nilai = Vec::with_capacity(args.len());
        for a in args { let x = self.codegen_expr(a, None)?; nilai.push(self.ambil_milik(a, x)?); }
        if method == "shuffle" {
            if nilai.len() != 1 {
                let m = format!("method `shuffle` `{}` butuh 1 argumen, dapat {}", nama, nilai.len());
                return Ok(self.gagal_vektor(&m, v.ty.clone()));
            }
            return Ok(self.acak_vektor(v, nama, j, &args[0], &nilai[0]));
        }
        if method == "to_array" {
            if !nilai.is_empty() {
                let m = format!("method `to_array` `{}` butuh 0 argumen, dapat {}", nama, nilai.len());
                return Ok(self.gagal_vektor(&m, JrgType::Slice(Box::new(JrgType::int_bawaan()))));
            }
            return Ok(self.ke_larik(v, nama, j));
        }
        let hasil_ty = nilai.first().map_or(JrgType::Slice(Box::new(JrgType::int_bawaan())), |x| x.ty.clone());
        if j.isi == Isi::Penanda {
            return Ok(self.gagal_vektor(&format!("`store` atas penanda `{}`", nama), hasil_ty));
        }
        if nilai.len() != 2 {
            let m = format!("method `store` `{}` butuh 2 argumen, dapat {}", nama, nilai.len());
            return Ok(self.gagal_vektor(&m, hasil_ty));
        }
        let tempat = self.spill_to_place(&nilai[0]);
        let sasaran = self.lokal_sementara(tempat.clone(), hasil_ty.clone(), span);
        if !self.simpan_vektor(v, nama, &sasaran, &nilai[0], &nilai[1], span)? { return Ok(self.gagal_kosong(hasil_ty)); }
        Ok(self.load_place(&tempat, &hasil_ty))
    }

    /// `-v` dan `v.abs()` atas lajur bulat: `MIN` bertanda gagal (`-(MIN)`, `abs(MIN)` di luar lebarnya), lajur tak
    /// bertanda bukan nol gagal untuk `-`; `abs` tak bertanda = identitas. Kalimat `simd::pesan_luber_lajur_satu`.
    fn satu_bulat(&mut self, v: &Val, nama: &'static str, j: Jenis, apa: &str) -> Val {
        let vt = super::types::vektor_llvm(nama);
        let (n, bertanda) = (j.n as usize, j.isi == simd::Isi::Bulat);
        if apa == "abs" && !bertanda { return v.clone(); }
        let el = format!("i{}", j.lebar);
        let konst = |x: &str| format!("<{}>", vec![format!("{} {}", el, x); n].join(", "));
        let gagal = self.fresh("vsg.");
        if bertanda {
            self.emit(format!("{} = icmp eq {} {}, {}", gagal, vt, v.text, konst(&format!("-{}", 1u128 << (j.lebar - 1)))));
        } else {
            self.emit(format!("{} = icmp ne {} {}, zeroinitializer", gagal, vt, v.text));
        }
        let (vtk, teks) = (vt.clone(), v.text.clone());
        let apa_s = apa.to_string();
        self.gagal_lajur(&gagal, n, |cg, k| {
            let x = cg.lajur_lebar(&vtk, &teks, k, bertanda);
            let isi = if apa_s == "-" { format!("-({})", TANDA[1]) } else { format!("abs({})", TANDA[1]) };
            let t = simd::pesan_luber_lajur_satu(j, TANDA[0], &isi);
            cg.panik_rakit(&t, &[cg_k(k), x.clone(), x]);
        });
        let (neg, r) = (self.fresh("vsn."), self.fresh("vs."));
        self.emit(format!("{} = sub {} zeroinitializer, {}", neg, vt, v.text));
        if apa == "-" { return Val { text: neg, ty: v.ty.clone() }; }
        let c = self.fresh("vsc.");
        self.emit(format!("{} = icmp slt {} {}, zeroinitializer", c, vt, v.text));
        self.emit(format!("{} = select <{} x i1> {}, {} {}, {} {}", r, n, c, vt, neg, vt, v.text));
        Val { text: r, ty: v.ty.clone() }
    }

    /// Method lajur bulat (`simd::metode_bulat`): `abs`, `min`/`max` per lajur, `sum`/`min_lane`/`max_lane` separuh-lipat
    /// — `sum` memeriksa luapan tiap langkah dalam urutan acuan (`i32x4(MAX, 1, -5, 0).sum()` tidak gagal).
    fn metode_bulat(&mut self, v: &Val, nama: &'static str, j: Jenis, method: &str, nilai: &[Val], hasil_ty: JrgType) -> Val {
        let vt = super::types::vektor_llvm(nama);
        let bertanda = j.isi == simd::Isi::Bulat;
        let el = format!("i{}", j.lebar);
        let pilih = |m: &str| match (m, bertanda) {
            ("min", true) => "slt", ("min", false) => "ult", (_, true) => "sgt", _ => "ugt",
        };
        match method {
            "abs" => self.satu_bulat(v, nama, j, "abs"),
            "min" | "max" => {
                let w = self.sebar(nama, j, &nilai[0]);
                let (c, r) = (self.fresh("vbm."), self.fresh("vbm."));
                self.emit(format!("{} = icmp {} {} {}, {}", c, pilih(method), vt, v.text, w));
                self.emit(format!("{} = select <{} x i1> {}, {} {}, {} {}", r, j.n, c, vt, v.text, vt, w));
                Val { text: r, ty: hasil_ty }
            }
            _ => {
                let (mut cur, mut n) = (v.text.clone(), j.n as usize);
                while n > 1 {
                    let h = n / 2;
                    let masker = |r: std::ops::Range<usize>| r.map(|i| format!("i32 {}", i)).collect::<Vec<_>>().join(", ");
                    let (lo, hi, g) = (self.fresh("vrl."), self.fresh("vrh."), self.fresh("vrg."));
                    let (src, dst) = (format!("<{} x {}>", n, el), format!("<{} x {}>", h, el));
                    self.emit(format!("{} = shufflevector {} {}, {} poison, <{} x i32> <{}>", lo, src, cur, src, h, masker(0..h)));
                    self.emit(format!("{} = shufflevector {} {}, {} poison, <{} x i32> <{}>", hi, src, cur, src, h, masker(h..n)));
                    if method == "sum" {
                        let f = format!("llvm.{}add.with.overflow.v{}i{}", if bertanda { "s" } else { "u" }, h, j.lebar);
                        let vi1 = format!("<{} x i1>", h);
                        self.ensure_extern(&format!("declare {{{}, {}}} @{}({}, {})", dst, vi1, f, dst, dst), &f);
                        let (hs, ov) = (self.fresh("vbh."), self.fresh("vbo."));
                        self.emit(format!("{} = call {{{}, {}}} @{}({} {}, {} {})", hs, dst, vi1, f, dst, lo, dst, hi));
                        self.emit(format!("{} = extractvalue {{{}, {}}} {}, 0", g, dst, vi1, hs));
                        self.emit(format!("{} = extractvalue {{{}, {}}} {}, 1", ov, dst, vi1, hs));
                        let (dk, lk, hk) = (dst.clone(), lo.clone(), hi.clone());
                        self.gagal_lajur(&ov, h, |cg, k| {
                            let (p, q) = (cg.lajur_lebar(&dk, &lk, k, bertanda), cg.lajur_lebar(&dk, &hk, k, bertanda));
                            let t = simd::pesan_luber_sum(j, TANDA[1], TANDA[2]);
                            cg.panik_rakit(&t, &[cg_k(k), p, q]);
                        });
                    } else {
                        let c = self.fresh("vrc.");
                        self.emit(format!("{} = icmp {} {} {}, {}", c, pilih(if method == "min_lane" { "min" } else { "max" }), dst, lo, hi));
                        self.emit(format!("{} = select <{} x i1> {}, {} {}, {} {}", g, h, c, dst, lo, dst, hi));
                    }
                    cur = g;
                    n = h;
                }
                let r = self.fresh("vbr.");
                self.emit(format!("{} = extractelement <1 x {}> {}, i64 0", r, el, cur));
                Val { text: r, ty: hasil_ty }
            }
        }
    }

    /// `wrap_*`, `lanes_*`, `all`/`any`, `select` (sesudah kalimat statisnya lolos di `metode_vektor`).
    fn metode_p3c(&mut self, v: &Val, nama: &'static str, j: Jenis, method: &str, nilai: &[Val], hasil_ty: JrgType) -> Val {
        let vt = super::types::vektor_llvm(nama);
        let (n, r) = (j.n as usize, self.fresh("vp."));
        match method {
            "wrap_add" | "wrap_sub" | "wrap_mul" => {
                let w = self.sebar(nama, j, &nilai[0]);
                let ins = match method { "wrap_add" => "add", "wrap_sub" => "sub", _ => "mul" };
                self.emit(format!("{} = {} {} {}, {}", r, ins, vt, v.text, w));
            }
            "all" | "any" => {
                let (c, f) = (self.fresh("vpc."), format!("llvm.vector.reduce.{}.v{}i1", if method == "all" { "and" } else { "or" }, n));
                self.emit(format!("{} = icmp ne {} {}, zeroinitializer", c, vt, v.text));
                self.ensure_extern(&format!("declare i1 @{}(<{} x i1>)", f, n), &f);
                self.emit(format!("{} = call i1 @{}(<{} x i1> {})", r, f, n, c));
                return self.from_i1(&r);
            }
            "select" => {
                let JrgType::Vektor(jn) = hasil_ty else { unreachable!("select menjawab vektor") };
                let jj = Jenis::dari_nama(jn).expect("nama vektor terdaftar");
                let (a, b) = (self.sebar(jn, jj, &nilai[0]), self.sebar(jn, jj, &nilai[1]));
                let c = self.fresh("vpc.");
                let ht = super::types::vektor_llvm(jn);
                self.emit(format!("{} = icmp ne {} {}, zeroinitializer", c, vt, v.text));
                self.emit(format!("{} = select <{} x i1> {}, {} {}, {} {}", r, n, c, ht, a, ht, b));
            }
            _ => {
                // `lanes_*` → penanda selebar lajurnya: benar = semua bit 1. Pecahan IEEE (NaN palsu kecuali `lanes_ne`).
                let w = self.sebar(nama, j, &nilai[0]);
                let pred = match (method, j.isi) {
                    ("lanes_eq", Isi::Pecahan) => "fcmp oeq", ("lanes_ne", Isi::Pecahan) => "fcmp une",
                    ("lanes_lt", Isi::Pecahan) => "fcmp olt", ("lanes_le", Isi::Pecahan) => "fcmp ole",
                    ("lanes_gt", Isi::Pecahan) => "fcmp ogt", (_, Isi::Pecahan) => "fcmp oge",
                    ("lanes_eq", _) => "icmp eq", ("lanes_ne", _) => "icmp ne",
                    ("lanes_lt", Isi::Bulat) => "icmp slt", ("lanes_le", Isi::Bulat) => "icmp sle",
                    ("lanes_gt", Isi::Bulat) => "icmp sgt", (_, Isi::Bulat) => "icmp sge",
                    ("lanes_lt", _) => "icmp ult", ("lanes_le", _) => "icmp ule",
                    ("lanes_gt", _) => "icmp ugt", _ => "icmp uge",
                };
                let c = self.fresh("vpc.");
                self.emit(format!("{} = {} {} {}, {}", c, pred, vt, v.text, w));
                self.emit(format!("{} = sext <{} x i1> {} to {}", r, n, c, hasil_ty.llvm_ty()));
            }
        }
        Val { text: r, ty: hasil_ty }
    }

    /// `==` dua vektor sejenis sebagai `i1`: tiap lajur sama (NaN = tidak sama, `-0.0 == 0.0`).
    pub(crate) fn sama_vektor_i1(&mut self, nama: &str, a: &str, b: &str) -> String {
        let j = Jenis::dari_nama(nama).expect("nama vektor terdaftar");
        let ty = super::types::vektor_llvm(nama);
        let c = self.fresh("vs.");
        if j.isi == Isi::Pecahan {
            self.emit(format!("{} = fcmp oeq {} {}, {}", c, ty, a, b));
        } else {
            self.emit(format!("{} = icmp eq {} {}, {}", c, ty, a, b));
        }
        let fungsi = format!("llvm.vector.reduce.and.v{}i1", j.n);
        self.ensure_extern(&format!("declare i1 @{}(<{} x i1>)", fungsi, j.n), &fungsi);
        let r = self.fresh("vsr.");
        self.emit(format!("{} = call i1 @{}(<{} x i1> {})", r, fungsi, j.n, c));
        r
    }
}

/// Tempat nilai yang diisi saat jalan di kalimat `panik_rakit` (nomor lajur, operand kiri, operand kanan).
const TANDA: [&str; 3] = ["\u{E001}", "\u{E002}", "\u{E003}"];

fn cg_k(k: &str) -> Val { Val { text: k.to_string(), ty: JrgType::lebar_mesin() } }

/// Lajur uji berisi 1 (penanda: benar) untuk mengambil kalimat yang diputuskan jenis dari definisi acuan — 1 tidak
/// pernah meluap, dibagi, atau menggeser keluar, jadi yang gagal di sini memang gagal untuk nilai apa pun.
fn lajur_satu(t: &JrgType) -> Option<simd::Lajur> {
    let JrgType::Vektor(n) = t else { return None };
    let j = Jenis::dari_nama(n)?;
    let mut l = simd::Lajur::nol(j);
    let s = match j.isi { Isi::Pecahan => simd::Skalar::F64(1.0), Isi::Penanda => simd::Skalar::Bool(true), _ => simd::Skalar::Bulat(1) };
    for i in 0..j.n as usize { let _ = l.tulis(i, s); }
    Some(l)
}

fn operand_uji<'a>(t: &JrgType, l: &'a Option<simd::Lajur>) -> simd::Operand<'a> {
    match l {
        Some(x) => simd::Operand::Vek(x),
        None if t.is_float() => simd::Operand::Skalar(simd::Skalar::F64(1.0)),
        None if *t == JrgType::Bool => simd::Operand::Skalar(simd::Skalar::Bool(true)),
        None => simd::Operand::Skalar(simd::Skalar::Bulat(1)),
    }
}

/// Jenis penanda `m{lebar}x{n}` untuk hasil bandingan atas `j`.
fn penanda_untuk(j: Jenis) -> Option<&'static str> {
    simd::SEMUA.iter().find(|(_, m)| m.isi == Isi::Penanda && m.lebar == j.lebar && m.n == j.n).map(|(n, _)| *n)
}

/// Tipe hasil method vektor (penurun dan penyimpul): `None` kalau belum bisa diputuskan (`select` tanpa jenis).
pub(crate) fn tipe_metode_vektor(nama: &'static str, method: &str, pilih: Option<&'static str>) -> Option<JrgType> {
    let j = Jenis::dari_nama(nama)?;
    Some(match method {
        "sum" | "min_lane" | "max_lane" => vektor_lajur(nama),
        "all" | "any" => JrgType::Bool,
        m if m.starts_with("lanes_") => JrgType::Vektor(penanda_untuk(j).unwrap_or(nama)),
        "select" => JrgType::Vektor(pilih?),
        "to_array" => JrgType::Slice(Box::new(match vektor_lajur(nama) {
            t if t.is_float() || matches!(t, JrgType::Bool | JrgType::U64) => t,
            _ => JrgType::int_bawaan(),
        })),
        "store" => return None,
        _ => JrgType::Vektor(nama),
    })
}

/// Literal bulat (juga `-k`) di larik indeks `shuffle`; selain itu `None` (indeks dibaca saat jalan).
fn literal_bulat(e: &Expr) -> Option<i128> {
    match e {
        Expr::Literal(crate::parser::LitKind::Int(n, _), _) => i128::try_from(*n).ok(),
        Expr::Unary { op: crate::parser::UnaryOp::Neg, expr, .. } => literal_bulat(expr).map(|n| -n),
        _ => None,
    }
}

/// Nama skalar dan lebar `konversi` lajur bulat `j` (untuk kalimat `x as T` yang sama dengan acuan).
fn lebar_skalar(j: Jenis) -> (&'static str, crate::interpreter::konversi::Lebar) {
    use crate::interpreter::konversi::Lebar as L;
    match (j.isi, j.lebar) {
        (Isi::Bulat, 8) => ("i8", L::I8), (Isi::Bulat, 16) => ("i16", L::I16),
        (Isi::Bulat, 32) => ("i32", L::I32), (Isi::Bulat, _) => ("i64", L::I64),
        (_, 8) => ("u8", L::U8), (_, 16) => ("u16", L::U16), (_, 32) => ("u32", L::U32), _ => ("u64", L::U64),
    }
}
