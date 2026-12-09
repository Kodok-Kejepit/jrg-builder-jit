// src/llvm/codegen_simd.rs — vektor SIMD di LLVM (`JRG_SIMD=1`): konstruktor, tampil, baca/tulis lajur, `==` (P3a),
// aritmetika lajur pecahan, negasi, reduksi dan method (P3b).
// Nilainya `<N x T>` (`types::vektor_llvm`); aturan dan kalimat tiap lajur dari `crate::simd`, satu definisi dengan
// interpreter dan VM. Rancangannya di `dokumentasi/src/llvm/rencana-pecahan-simd.md` (P3).

use super::codegen::{Codegen, Val};
use super::codegen_konversi::{Cetak, PENANDA};
use super::types::{vektor_lajur, JrgType};
use crate::lexer::Span;
use crate::parser::Expr;
use crate::simd::{self, Isi, Jenis};

/// Nomor lajur yang ditulis: tetap (konstruktor) atau register `i64` (`v[i] = x`).
enum Ke { Tetap(usize), Jalan(String) }

/// Tempat nomor lajur di kalimat yang dirakit saat jalan.
const TANDA_LAJUR: &str = "\u{E001}";

impl Codegen {
    /// `f32x4(..)` dst. — `None` kalau `nama` bukan konstruktor vektor (atau sakelarnya mati).
    pub(crate) fn coba_builtin_simd(&mut self, nama: &str, args: &[Expr], span: Span) -> Option<Result<Val, String>> {
        if !simd::simd_sungguhan() { return None; }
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
        let arit = match op {
            BinaryOp::Add => Some((simd::Op::Tambah, "+", "fadd")), BinaryOp::Sub => Some((simd::Op::Kurang, "-", "fsub")),
            BinaryOp::Mul => Some((simd::Op::Kali, "*", "fmul")), BinaryOp::Div => Some((simd::Op::Bagi, "/", "fdiv")),
            _ => None,
        };
        if let Some((o, simbol, ins)) = arit { return Ok(self.arit_vektor(o, simbol, ins, lv, rv)); }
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
            JrgType::Vektor(_) => "zeroinitializer".to_string(),
            t if t.is_float() => "0.0".to_string(),
            JrgType::Bool => "false".to_string(),
            _ => "0".to_string(),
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

    /// `a op b` per lajur (`simd::biner`): kalimat yang bisa diputuskan dari jenisnya diambil dari definisi acuan atas
    /// lajur nol (beda jenis, lajur bulat), sisanya (skalar yang tidak muat lajurnya) diperiksa saat jalan. Lajur `f32`
    /// langsung `fadd float`: lewat `f64` lalu dibulatkan memberi hasil yang sama untuk `+ - * /` (53 >= 2*24 + 2).
    fn arit_vektor(&mut self, o: simd::Op, simbol: &str, ins: &str, lv: &Val, rv: &Val) -> Val {
        let nama = match (&lv.ty, &rv.ty) {
            (JrgType::Vektor(n), _) | (_, JrgType::Vektor(n)) => *n,
            _ => unreachable!("salah satu sisi vektor"),
        };
        let j = Jenis::dari_nama(nama).expect("nama vektor terdaftar");
        let ty = JrgType::Vektor(nama);
        let bilangan = |t: &JrgType| matches!(t, JrgType::Vektor(_)) || t.is_int() || t.is_float();
        if !bilangan(&lv.ty) || !bilangan(&rv.ty) {
            let p = crate::interpreter::pesan_op_biner(simbol, &lv.ty.nama_typeof(), &rv.ty.nama_typeof());
            return self.gagal_vektor(&p, ty);
        }
        let nol = |t: &JrgType| match t { JrgType::Vektor(n) => Jenis::dari_nama(n).map(simd::Lajur::nol), _ => None };
        let (la, lb) = (nol(&lv.ty), nol(&rv.ty));
        fn opd(l: &Option<simd::Lajur>) -> simd::Operand<'_> {
            match l { Some(x) => simd::Operand::Vek(x), None => simd::Operand::Skalar(simd::Skalar::F64(0.0)) }
        }
        if let Err(m) = simd::biner(o, opd(&la), opd(&lb)) { return self.gagal_vektor(&m, ty); }
        let (a, b) = (self.sebar(nama, j, lv), self.sebar(nama, j, rv));
        let r = self.fresh("va.");
        self.emit(format!("{} = {} {} {}, {}", r, ins, ty.llvm_ty(), a, b));
        Val { text: r, ty }
    }

    /// `-v` per lajur (`simd::negasi`).
    pub(crate) fn negasi_vektor(&mut self, v: &Val, nama: &'static str) -> Val {
        let j = Jenis::dari_nama(nama).expect("nama vektor terdaftar");
        if let Err(m) = simd::negasi(&simd::Lajur::nol(j)) { return self.gagal_vektor(&m, v.ty.clone()); }
        let r = self.fresh("vn.");
        self.emit(format!("{} = fneg {} {}", r, v.ty.llvm_ty(), v.text));
        Val { text: r, ty: v.ty.clone() }
    }

    /// `v.sum()`, `v.min(w)`, … (`simd::metode`): jenis argumen dulu (seperti pintu acuan), lalu kalimat dari definisi
    /// acuan atas lajur nol (lajur bulat, jumlah argumen, `bool`), lalu skalar di-splat dengan aturan lajur saat jalan.
    pub(crate) fn metode_vektor(&mut self, v: &Val, nama: &'static str, method: &str, args: &[Expr], span: Span)
        -> Result<Val, String> {
        let j = Jenis::dari_nama(nama).expect("nama vektor terdaftar");
        let reduksi = matches!(method, "sum" | "min_lane" | "max_lane");
        let hasil_ty = if reduksi { vektor_lajur(nama) } else { JrgType::Vektor(nama) };
        let mut nilai = Vec::with_capacity(args.len());
        for a in args { nilai.push(self.codegen_expr(a, None)?); }
        let mut beda = None;
        for x in &nilai {
            match &x.ty {
                JrgType::Vektor(m) if *m != nama => { beda.get_or_insert(*m); }
                t if matches!(t, JrgType::Vektor(_)) || t.is_int() || t.is_float() || *t == JrgType::Bool => {}
                lain => return Ok(self.gagal_vektor(
                    &format!("lajur vektor berisi angka, dapat `{}`", lain.nama_typeof()), hasil_ty)),
            }
        }
        // Argumen vektor diwakili lajur nol JENISNYA SENDIRI, jadi kalimat acuan untuk vektor jenis lain ikut terbawa.
        let nol = simd::Lajur::nol(j);
        let nol_arg: Vec<Option<simd::Lajur>> = nilai.iter().map(|x| match &x.ty {
            JrgType::Vektor(m) => Jenis::dari_nama(m).map(simd::Lajur::nol), _ => None,
        }).collect();
        let ops: Vec<simd::Operand> = nilai.iter().zip(&nol_arg).map(|(x, l)| match (&x.ty, l) {
            (_, Some(l)) => simd::Operand::Vek(l),
            (JrgType::Bool, _) => simd::Operand::Skalar(simd::Skalar::Bool(false)),
            _ => simd::Operand::Skalar(simd::Skalar::F64(0.0)),
        }).collect();
        if let Some(Err(m)) = simd::metode(method, &nol, &ops) { return Ok(self.gagal_vektor(&m, hasil_ty)); }
        // Acuan yang belum menolak vektor jenis lain membacanya lajur demi lajur tanpa suara; LLVM menolak saat kompilasi.
        if let Some(m) = beda {
            return Err(super::galat::tandai(span, format!(
                "argumen method `{}` atas `{}` harus `{}` atau bilangan, dapat `{}`", method, nama, nama, m)));
        }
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
