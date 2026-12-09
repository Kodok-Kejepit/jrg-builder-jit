// src/llvm/codegen_access.rs — jrgc LLVM backend — src/llvm/codegen_access.rs
// Places (lvalues), aggregate construction, calls, and Option/Result +

#![allow(dead_code)]

use crate::parser::*;
use crate::lexer::Span;

use super::codegen::{Codegen, Val};
use super::types::*;

pub fn pattern_simple_name_pub(p: &Pattern) -> Option<String> {
    match p {
        Pattern::Ident { name, .. } => Some(name.clone()),
        Pattern::Ref { inner, .. } => pattern_simple_name_pub(inner),
        _ => None,
    }
}

/// Nilai yang jenisnya lain dari tempat yang ditujunya. Dua mesin acuan membiarkan nilainya
/// apa adanya; LLVM butuh satu jenis per tempat, jadi ia menolak alih-alih mengubahnya.
pub fn pesan_ganti_jenis(dari: &str, ke: &str) -> String {
    format!("nilai `{dari}` masuk ke tempat yang bertipe `{ke}` — backend LLVM butuh satu jenis \
             per tempat dan tidak mengubah jenis nilai diam-diam\n\
             bantuan: tulis konversinya (`x as {ke}`; literal bulat di tempat pecahan ditulis `7.0`), \
             samakan jenis kedua sisinya, atau jalankan tanpa `--emit-llvm`")
}

impl Codegen {
    /// Bulat ke tempat `f32` (keputusan 2026-12-08): `sitofp`, lalu dibalik dan dibandingkan — beda (atau di luar
    /// jangkauan tipenya) gagal keras saat jalan dengan kalimat bersama `pesan_bulat_tak_tepat_f32`.
    fn bulat_ke_f32(&mut self, v: &Val) -> Val {
        use crate::interpreter::konversi::pesan_bulat_tak_tepat_f32 as pesan;
        // Literal yang pasti tepat tanpa pemeriksaan; selain itu diperiksa SAAT JALAN, juga yang pasti gagal — waktu
        // gagalnya sama dengan acuan (keluaran sebelumnya tetap tercetak), pengoptimal melipat sisanya.
        if let Ok(n) = v.text.parse::<i128>() {
            if (n as f32) as i128 == n && n.unsigned_abs() <= 1 << 24 { return self.coerce_longgar(v, &JrgType::F32); }
        }
        let f = self.coerce_longgar(v, &JrgType::F32);
        let (bit, bertanda) = (v.ty.int_bits().unwrap_or(64), v.ty.is_signed_int());
        let batas = if bertanda { 2f64.powi(bit as i32 - 1) } else { 2f64.powi(bit as i32) };
        let (lewat, balik, beda, gagal) = (self.fresh("bf.l."), self.fresh("bf.b."), self.fresh("bf.d."), self.fresh("bf.g."));
        let d = self.fresh("bf.x.");
        self.emit(format!("{} = fpext float {} to double", d, f.text));
        self.emit(format!("{} = fcmp oge double {}, {}", lewat, d, super::codegen_expr::fmt_hexfloat(batas)));
        let aman = self.fresh("bf.a.");
        self.emit(format!("{} = select i1 {}, float 0.0, float {}", aman, lewat, f.text));
        self.emit(format!("{} = {} float {} to {}", balik, if bertanda { "fptosi" } else { "fptoui" }, aman, v.ty.llvm_ty()));
        self.emit(format!("{} = icmp ne {} {}, {}", beda, v.ty.llvm_ty(), balik, v.text));
        self.emit(format!("{} = or i1 {}, {}", gagal, lewat, beda));
        let (vv, ff) = (v.clone(), f.clone());
        let nol = Span { lo: crate::lexer::BytePos(0), hi: crate::lexer::BytePos(0), file_id: 0 };
        self.gagal_bila(&gagal, |cg| {
            let pola = pesan("\u{E003}", "\u{E004}");
            let (pre, sisa) = pola.split_once('\u{E003}').unwrap_or((&pola, ""));
            let (tengah, suf) = sisa.split_once('\u{E004}').unwrap_or((sisa, ""));
            let isi = (|| {
                let a = cg.do_cast(&vv, &JrgType::Str, nol)?;
                let t = cg.intern_string(tengah);
                let b = cg.do_cast(&ff, &JrgType::Str, nol)?;
                let x = cg.str_concat(&a, &t)?;
                cg.str_concat(&x, &b)
            })();
            match isi {
                Ok(isi) => cg.panik_sisip(&format!("{}{}{}", pre, super::codegen_konversi::PENANDA, suf),
                    &super::codegen_konversi::Cetak::Teks(isi)),
                Err(_) => cg.panik(&pesan("?", "?")),
            }
        });
        f
    }

    // ── coercion ─────────────────────────────────────────────────────────

    /// `coerce` yang boleh mengganti jenis: promosi bulat ke pecahan, rune lawan angka, dan
    /// truthiness. Untuk situs yang MEMANG meminta itu (kondisi, argumen `math::`, `as`).
    pub fn coerce_longgar(&mut self, v: &Val, target: &JrgType) -> Val {
        let lama = std::mem::replace(&mut self.koersi_longgar, true);
        let r = self.coerce(v, target);
        self.koersi_longgar = lama;
        r
    }

    /// Argumen yang HARUS bilangan bulat (jumlah, indeks, milidetik): `rune` ditolak dengan
    /// kalimat acuan, tidak dibaca sebagai kodenya. Jenis lain sudah ditolak `coerce`.
    pub fn bulat_arg(&mut self, v: &Val, siapa: &str, span: crate::lexer::Span) -> Result<Val, String> {
        if v.ty == JrgType::Rune {
            let awalan = if siapa.is_empty() { String::new() } else { format!("{}: ", siapa) };
            return Err(super::galat::tandai(span, format!(
                "{}butuh bilangan bulat, dapat `{}`", awalan, v.ty.nama_typeof())));
        }
        // `u64`/`i128` yang tidak muat 64 bit bertanda ditolak saat jalan: dulu `u64::MAX` dibaca -1 dan `2^64` dibaca 0,
        // jadi `math::gcd`/`range`/`str::repeat` menjawab salah tanpa suara (AGI-20261120-05).
        Ok(self.ke_i64_terperiksa(v, if siapa.is_empty() { "argumen bulat" } else { siapa }))
    }

    /// Bulat yang mengalir ke tempat bertipe bulat lain (anotasi, parameter, kembalian, field, elemen) harus muat di
    /// sana: dulu dipotong atau dibaca ulang tandanya diam-diam (`-1` di `uint` jadi 18446744073709551615, `300` di
    /// `u8` jadi 44). Konversi tertulis (`as`, `int()`) lewat `coerce_longgar` dan aturan konversinya sendiri.
    pub(crate) fn periksa_muat_bulat(&mut self, v: &Val, target: &JrgType) {
        let (fb, tb) = (v.ty.int_bits().unwrap_or(64), target.int_bits().unwrap_or(64));
        let (fs, ts) = (v.ty.is_signed_int(), target.is_signed_int());
        if (fs == ts && tb >= fb) || (!fs && ts && tb > fb) { return; }
        let (lo, hi) = super::codegen_konversi::jangkauan(target);
        if let Ok(n) = v.text.parse::<i128>() {
            if n >= lo && (n <= hi || *target == JrgType::U128) { return; }
        }
        let t = v.ty.llvm_ty();
        let mut syarat: Vec<String> = Vec::new();
        if fs && !ts {
            let c = self.fresh("mbl.");
            self.emit(format!("{} = icmp slt {} {}, 0", c, t, v.text));
            syarat.push(c);
        }
        if tb < fb || (!fs && ts && tb == fb) {
            let c = self.fresh("mbl.");
            self.emit(format!("{} = icmp {} {} {}, {}", c, if fs { "sgt" } else { "ugt" }, t, v.text, hi));
            syarat.push(c);
            if fs && ts {
                let c = self.fresh("mbl.");
                self.emit(format!("{} = icmp slt {} {}, {}", c, t, v.text, lo));
                syarat.push(c);
            }
        }
        let mut gagal = syarat[0].clone();
        for c in &syarat[1..] {
            let o = self.fresh("mbl.");
            self.emit(format!("{} = or i1 {}, {}", o, gagal, c));
            gagal = o;
        }
        let pesan = format!("nilai {} tidak muat di `{}` ({} sampai {}) — backend LLVM menyimpan nilai selebar \
            anotasinya, dua mesin lain menyimpannya utuh. Pakai tipe yang lebih lebar, atau jalankan tanpa `--emit-llvm`",
            super::codegen_konversi::PENANDA, target.display_name(), lo,
            if *target == JrgType::U128 { u128::MAX.to_string() } else { hi.to_string() });
        let cetak = super::codegen_konversi::Cetak::Bulat(v.clone());
        self.gagal_bila(&gagal, |cg| cg.panik_sisip(&pesan, &cetak));
    }

    pub fn coerce(&mut self, v: &Val, target: &JrgType) -> Val {
        if v.ty == *target { return v.clone(); }
        if *target == JrgType::Unit { return Val::unit(); }
        // Masuk-kotak adalah sebuah KOERSI, bukan operasi yang harus ditulis di tiap
        // situs: sebuah `i64` yang menuju tempat bertipe campur memang berarti …
        if *target == JrgType::Any {
            let sp = crate::lexer::Span { lo: crate::lexer::BytePos(0), hi: crate::lexer::BytePos(0), file_id: 0 };
            if let Ok(k) = self.kotak_any(v, sp) { return k; }
        }
        // Dict campur ke `dict` bernilai bertag: penyangganya sama, yang hilang cuma tabel per-kunci.
        if let (JrgType::DictCampur(_), JrgType::Dict(e)) = (&v.ty, target) {
            if **e == JrgType::Any { return Val { text: v.text.clone(), ty: target.clone() }; }
        }
        // Struct hasil `json::merge` lawan struct asalnya: field demi field, diperiksa saat jalan.
        if let Some(p) = self.asal_lebih(&v.ty) {
            if *target == JrgType::Struct(p.clone()) { return self.lebih_ke_struct(v, &p); }
        }
        if let (Some(p), JrgType::Struct(_)) = (self.asal_lebih(target), &v.ty) {
            if let Some(r) = self.struct_ke_lebih(v, &p) { return r; }
        }
        // Instans struct generik ke instans lain dari struct yang sama (`Adegan<Menu>` ke
        // `Adegan<campur>`): field demi field.
        if let (JrgType::Struct(a), JrgType::Struct(b)) = (&v.ty, target) {
            if a != b && super::generik::dasar(a) == super::generik::dasar(b) {
                let (la, lb) = (self.types.structs.get(a).cloned(), self.types.structs.get(b).cloned());
                if let (Some(la), Some(lb)) = (la, lb) {
                    if la.fields.len() == lb.fields.len() {
                        let mut kini = "undef".to_string();
                        for (i, ((_, ta), (_, tb))) in la.fields.iter().zip(lb.fields.iter()).enumerate() {
                            let e = self.fresh("sgi.");
                            self.emit(format!("{} = extractvalue {} {}, {}", e, v.ty.llvm_ty(), v.text, i));
                            let c = self.coerce(&Val { text: e, ty: ta.clone() }, tb);
                            let r = self.fresh("sgo.");
                            self.emit(format!("{} = insertvalue {} {}, {} {}, {}", r, target.llvm_ty(), kini, tb.llvm_ty(), c.text, i));
                            kini = r;
                        }
                        return Val { text: kini, ty: target.clone() };
                    }
                }
            }
        }
        // Fungsi ke fungsi beda tipe yang menyebut nilai bertag: dibungkus adaptor.
        if let (JrgType::Fn(p1, r1), JrgType::Fn(p2, r2)) = (&v.ty, target) {
            // `Option<T>` lawan `Option<bertag>` juga: `coerce` di adaptor mengotakkan atau membuka isinya.
            let opsi = |a: &JrgType, b: &JrgType| match (a, b) {
                (JrgType::Enum(x), JrgType::Enum(y)) => match (self.option_args.get(x), self.option_args.get(y)) {
                    (Some(tx), Some(ty)) => (*tx == JrgType::Any) != (*ty == JrgType::Any)
                        && super::codegen_any::tag_untuk(if *tx == JrgType::Any { ty } else { tx }).is_some(),
                    _ => false,
                },
                _ => false,
            };
            let bisa = |a: &JrgType, b: &JrgType| a == b || *a == JrgType::Any || *b == JrgType::Any || opsi(a, b)
                || matches!((a, b), (JrgType::Array(x, _), JrgType::Slice(y)) if super::codegen_any::luruh(x) == **y || **y == JrgType::Any);
            if p1.len() == p2.len() && p1.iter().zip(p2.iter()).all(|(a, b)| bisa(a, b)) && (bisa(r1, r2) || **r2 == JrgType::Unit) {
                return self.adaptasi_fungsi(v, target);
            }
        }
        // `nil` boleh mengisi slot nilai-fungsi yang belum terisi.
        if matches!(v.ty, JrgType::Nil) {
            if let JrgType::Fn(..) = target {
                return Val { text: "zeroinitializer".to_string(), ty: target.clone() };
            }
        }

        // `array<T>` menuju tempat ber-elemen campur: tiap elemennya masuk kotak.
        if let (JrgType::Slice(e1), JrgType::Slice(e2)) = (&v.ty, target) {
            if **e2 == JrgType::Any && **e1 != JrgType::Any {
                let e1 = (**e1).clone();
                if let Some(r) = self.kotak_tiap_elemen(v, &e1) { return r; }
            }
            // Kebalikannya, untuk elemen skalar: tiap kotak dibuka dan diperiksa tagnya.
            let skalar = !matches!(**e2, JrgType::Any | JrgType::Slice(_) | JrgType::Array(..) | JrgType::Dict(_));
            if **e1 == JrgType::Any && skalar {
                let e2 = (**e2).clone();
                if let Some(r) = self.buka_tiap_elemen(v, &e2) { return r; }
            }
            // Elemen agregat ber-isi buram (`[][]Option<int>`): tiap kotak dibuka sampai ke dalam.
            if **e1 == JrgType::Any && !skalar && **e2 != JrgType::Any {
                let e2 = (**e2).clone();
                if let Some(r) = self.ubah_tiap_elemen(v, &JrgType::Any, &e2) { return r; }
            }
        }
        if let (JrgType::Dict(e1), JrgType::Dict(e2)) = (&v.ty, target) {
            if **e1 == JrgType::Any && **e2 != JrgType::Any
                && (super::codegen_any::tag_untuk(e2) == Some(super::codegen_any::TAG_BURAM)
                    || matches!(**e2, JrgType::Slice(_) | JrgType::Array(..) | JrgType::Dict(_))) {
                let e2 = (**e2).clone();
                if let Some(r) = self.ubah_tiap_nilai(v, &JrgType::Any, &e2) { return r; }
            }
        }
        // `Option<nilai bertag>` (mis. `None` tanpa petunjuk) menuju `Option<T>`: isinya dibuka, tagnya diperiksa.
        if let (JrgType::Enum(a), JrgType::Enum(b)) = (&v.ty, target) {
            if let (Some(JrgType::Any), Some(tb)) = (self.option_args.get(a).cloned(), self.option_args.get(b).cloned()) {
                if tb != JrgType::Any && super::codegen_any::tag_untuk(&tb).is_some() {
                    if let Some(r) = self.buka_isi_opsi(v, &tb, b) { return r; }
                }
            }
        }
        // `Option<T>` menuju `Option` bernilai bertag: isinya (kalau ada) masuk kotak.
        if let (JrgType::Enum(a), JrgType::Enum(b)) = (&v.ty, target) {
            if let (Some(ta), Some(JrgType::Any)) = (self.option_args.get(a).cloned(), self.option_args.get(b).cloned()) {
                if ta != JrgType::Any && super::codegen_any::tag_untuk(&ta).is_some() {
                    if let Some(r) = self.kotak_isi_opsi(v, &ta, b) { return r; }
                }
            }
        }
        if let (JrgType::Dict(e1), JrgType::Dict(e2)) = (&v.ty, target) {
            if **e2 == JrgType::Any && **e1 != JrgType::Any {
                let e1 = (**e1).clone();
                if let Some(r) = self.kotak_tiap_nilai(v, &e1) { return r; }
            }
        }
        // Titik N `dict<K, f32>`: literal dict (`::dict::from_pairs`) datang sebagai `dict<float>`/`dict<int>`; tiap nilai
        // disempitkan lewat `coerce` per nilai (pecahan dibulatkan, bulat tepat diperiksa) — seperti acuan.
        if let (JrgType::Dict(e1), JrgType::Dict(e2)) = (&v.ty, target) {
            if **e2 == JrgType::F32 && (e1.is_float() || e1.is_int()) && **e1 != JrgType::F32
                && crate::interpreter::konversi::f32_sungguhan() {
                let e1 = (**e1).clone();
                if let Some(r) = self.ubah_tiap_nilai(v, &e1, &JrgType::F32) { return r; }
            }
        }
        // Peluruhan di DALAM slice atau dict: `array<[2]i64>` jadi `array<array<i64>>`.
        if let (JrgType::Slice(e1), JrgType::Slice(e2)) = (&v.ty, target) {
            if e1 != e2 && (super::codegen_any::luruh(e1) == **e2 || isi_jadi_bertag(e1, e2) || isi_dibuka(e1, e2)) {
                let (e1, e2) = ((**e1).clone(), (**e2).clone());
                if let Some(r) = self.ubah_tiap_elemen(v, &e1, &e2) { return r; }
            }
        }
        if let (JrgType::Dict(e1), JrgType::Dict(e2)) = (&v.ty, target) {
            if e1 != e2 && (super::codegen_any::luruh(e1) == **e2 || isi_jadi_bertag(e1, e2)) {
                let (e1, e2) = ((**e1).clone(), (**e2).clone());
                if let Some(r) = self.ubah_tiap_nilai(v, &e1, &e2) { return r; }
            }
        }
        // Peluruhan BERSARANG: `[2][1]i64` jadi `array<array<i64>>`.
        if let (JrgType::Array(e1, n), JrgType::Slice(e2)) = (&v.ty, target) {
            if e1 != e2 && **e1 != JrgType::Unit {
                let (e1, e2, n) = ((**e1).clone(), (**e2).clone(), *n);
                let tempat = self.spill_to_place(v);
                let buf = self.buffer_baru(&n.to_string(), &e2);
                for i in 0..n {
                    let sp = self.fresh("nds.");
                    self.emit(format!("{} = getelementptr {}, ptr {}, i64 0, i64 {}",
                        sp, v.ty.llvm_ty(), tempat, i));
                    let sv = self.load_place(&sp, &e1);
                    let cv = self.coerce(&sv, &e2);
                    let dp = self.fresh("ndd.");
                    self.emit(format!("{} = getelementptr {}, ptr {}, i64 {}",
                        dp, e2.llvm_ty(), buf, i));
                    self.emit(format!("store {} {}, ptr {}", e2.llvm_ty(), cv.text, dp));
                }
                return self.rakit_slice(&buf, &n.to_string(), &e2);
            }
        }
        if let JrgType::Array(e1, n) = &v.ty {
            if let JrgType::Slice(e2) = target {
                if e1 == e2 {
                    // Isinya DISALIN ke heap: slice hasilnya boleh hidup lebih lama dari fungsi ini
                    // (`return [v]`, `K { xs: [v] }`, `Some([v])`). Dulu ia menunjuk tumpahan di
                    // stack, dan pembacanya mendapat sampah sesudah fungsinya kembali.
                    let slot = self.spill_to_place(v);
                    let ptr = if *n == 0 { "null".to_string() } else {
                        let e = (**e1).clone();
                        let buf = self.buffer_baru(&n.to_string(), &e);
                        let byte = self.types.sizeof(&e) * *n;
                        self.ensure_extern("declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)", "llvm.memcpy.p0.p0.i64");
                        self.emit(format!("call void @llvm.memcpy.p0.p0.i64(ptr {}, ptr {}, i64 {}, i1 false)", buf, slot, byte));
                        buf
                    };
                    let s1 = self.fresh("decayv.");
                    self.emit(format!("{} = insertvalue %JrgSlice undef, ptr {}, 0", s1, ptr));
                    let s2 = self.fresh("decayv.");
                    self.emit(format!("{} = insertvalue %JrgSlice {}, i64 {}, 1", s2, s1, n));
                    return Val { text: s2, ty: target.clone() };
                }
            }
        }
        // Titik N bertipe `f32`: anotasinya BERLAKU, bulat yang tepat jadi `f32`, yang tidak tepat gagal keras.
        if !self.koersi_longgar && *target == JrgType::F32 && v.ty.is_int()
            && crate::interpreter::konversi::f32_sungguhan() {
            return self.bulat_ke_f32(v);
        }
        // JENIS sebuah nilai tidak pernah berubah diam-diam: bulat jadi pecahan, rune jadi
        // angka (atau sebaliknya), dan apa pun jadi `bool` cuma lewat `coerce_longgar`.
        if !self.koersi_longgar && v.ty != JrgType::Any && v.ty != JrgType::Never {
            let ganti = (v.ty.is_int() && target.is_float())
                || ((v.ty == JrgType::Rune) != (*target == JrgType::Rune)
                    && v.ty.berbasis_int() && target.berbasis_int())
                || (*target == JrgType::Bool && v.ty != JrgType::Bool);
            if ganti {
                self.lapor_koersi(pesan_ganti_jenis(&v.ty.nama_typeof(), &target.nama_typeof()));
                return Val { text: "undef".to_string(), ty: target.clone() };
            }
        }
        // `berbasis_int`, bukan `is_int`: `rune` direpresentasikan sebagai `i32` dan
        // boleh di-cast ke/dari bilangan bulat (diukur: `'h' as int` = 104, `104 as …
        if v.ty.berbasis_int() && target.berbasis_int() {
            if !self.koersi_longgar && v.ty.is_int() && target.is_int() { self.periksa_muat_bulat(v, target); }
            let from_bits = v.ty.int_bits().unwrap();
            let to_bits = target.int_bits().unwrap();
            if from_bits == to_bits { return Val { text: v.text.clone(), ty: target.clone() }; }
            let r = self.fresh("cvt.");
            if to_bits > from_bits {
                let instr = if v.ty.is_signed_int() { "sext" } else { "zext" };
                self.emit(format!("{} = {} {} {} to {}", r, instr, v.ty.llvm_ty(), v.text, target.llvm_ty()));
            } else {
                self.emit(format!("{} = trunc {} {} to {}", r, v.ty.llvm_ty(), v.text, target.llvm_ty()));
            }
            return Val { text: r, ty: target.clone() };
        }
        if v.ty.is_int() && target.is_float() {
            let r = self.fresh("cvt.");
            let instr = if v.ty.is_signed_int() { "sitofp" } else { "uitofp" };
            self.emit(format!("{} = {} {} {} to {}", r, instr, v.ty.llvm_ty(), v.text, target.llvm_ty()));
            return Val { text: r, ty: target.clone() };
        }
        // Pecahan tidak pernah jadi bilangan bulat diam-diam — di acuan tidak ada konversi
        // implisit yang membuang informasi. Dulu `1 + 2.5` = 3 dan `1 == 1.5` = true di sini.
        if v.ty.is_float() && target.is_int() {
            self.lapor_koersi(crate::interpreter::konversi::pesan_tanpa_potong_diam(
                "float", &target.nama_typeof()));
            return Val { text: "undef".to_string(), ty: target.clone() };
        }
        if v.ty.is_float() && target.is_float() {
            let from_bits = if v.ty == JrgType::F64 { 64 } else { 32 };
            let to_bits = if *target == JrgType::F64 { 64 } else { 32 };
            let r = self.fresh("cvt.");
            let instr = if to_bits > from_bits { "fpext" } else { "fptrunc" };
            self.emit(format!("{} = {} {} {} to {}", r, instr, v.ty.llvm_ty(), v.text, target.llvm_ty()));
            return Val { text: r, ty: target.clone() };
        }
        // ── ke `bool`: truthiness, bukan pemotongan bit ────────────────────
        if *target == JrgType::Bool && v.ty == JrgType::Nil {
            return Val { text: "0".to_string(), ty: JrgType::Bool };
        }
        // Nilai bertag di kondisi (`if x`, `&&`, predikat HOF): aturan truthiness acuan dipilih dari tagnya saat jalan.
        // Aliran nilai biasa (anotasi, parameter) tetap membuka ketat lewat `buka_terperiksa`.
        if *target == JrgType::Bool && v.ty == JrgType::Any && self.koersi_longgar {
            return self.kebenaran_any(v);
        }
        if *target == JrgType::Bool && v.ty.is_int() {
            let r = self.fresh("tri.");
            self.emit(format!("{} = icmp ne {} {}, 0", r, v.ty.llvm_ty(), v.text));
            return self.from_i1(&r);
        }
        if *target == JrgType::Bool && v.ty.is_float() {
            // `one` = ordered-and-not-equal, jadi NaN menghasilkan **false**.
            let r = self.fresh("trf.");
            self.emit(format!("{} = fcmp one {} {}, 0.0", r, v.ty.llvm_ty(), v.text));
            return self.from_i1(&r);
        }
        if *target == JrgType::Bool && v.ty == JrgType::Str {
            // String: panjang, bukan isi. Diukur: `"0"` truthy.
            let (_, len) = self.split_str(v);
            let r = self.fresh("trs.");
            self.emit(format!("{} = icmp ne i64 {}, 0", r, len));
            return self.from_i1(&r);
        }

        // Sisa aturan truthiness acuan: yang kosong falsy, rune/struct/enum/fungsi selalu truthy.
        if *target == JrgType::Bool {
            let tetap = match &v.ty {
                JrgType::Unit => Some(false),
                JrgType::Array(_, n) => Some(*n != 0),
                JrgType::Tuple(ts) => Some(!ts.is_empty()),
                JrgType::Rune | JrgType::Struct(_) | JrgType::Enum(_) | JrgType::Fn(..) => Some(true),
                _ => None,
            };
            if let Some(b) = tetap {
                return Val { text: if b { "1" } else { "0" }.to_string(), ty: JrgType::Bool };
            }
            if matches!(v.ty, JrgType::Slice(_) | JrgType::Dict(_)) {
                let (n, r) = (self.fresh("trn."), self.fresh("tra."));
                self.emit(format!("{} = extractvalue {} {}, 1", n, v.ty.llvm_ty(), v.text));
                self.emit(format!("{} = icmp ne i64 {}, 0", r, n));
                return self.from_i1(&r);
            }
        }
        // Tuple ke tuple sama panjang: elemen demi elemen (`(i64, [2]i64)` ke `(i64, array<i64>)`).
        if let (JrgType::Tuple(a), JrgType::Tuple(b)) = (&v.ty, target) {
            if a.len() == b.len() && !a.is_empty() {
                let (a, b) = (a.clone(), b.clone());
                let mut kini = "undef".to_string();
                for (i, (ta, tb)) in a.iter().zip(b.iter()).enumerate() {
                    let e = self.fresh("tpe.");
                    self.emit(format!("{} = extractvalue {} {}, {}", e, v.ty.llvm_ty(), v.text, i));
                    let c = self.coerce(&Val { text: e, ty: ta.clone() }, tb);
                    let r = self.fresh("tpi.");
                    self.emit(format!("{} = insertvalue {} {}, {} {}, {}", r, target.llvm_ty(), kini, tb.llvm_ty(), c.text, i));
                    kini = r;
                }
                return Val { text: kini, ty: target.clone() };
            }
        }

        // `bool` bukan angka: `[1, 2][true]` dulu membaca elemen ke-1 di sini saja.
        if v.ty == JrgType::Bool && target.is_int() {
            self.lapor_koersi(crate::interpreter::konversi::pesan_tanpa_potong_diam(
                "bool", &target.nama_typeof()));
            return Val { text: "undef".to_string(), ty: target.clone() };
        }
        // `Never` is the type of an expression that cannot produce a value because
        // control flow already left (a `return`/`break` tail, a diverging arm).
        if v.ty == JrgType::Never {
            return Val { text: "undef".to_string(), ty: target.clone() };
        }
        if v.ty == JrgType::Any {
            if let Some(r) = self.buka_terperiksa(v, target) { return r; }
        }
        // Nothing above matched, so this is a conversion the backend has no lowering
        // for.
        self.lapor_koersi(format!(
            "tidak bisa memakai nilai bertipe `{}` sebagai `{}`{}",
            v.ty.display_name(),
            target.display_name(),
            if v.ty == JrgType::Unit {
                " — ekspresi ini tidak menghasilkan nilai. \
                 Statement `if`/`while`/`for`/`loop` bukan ekspresi di JRG: \
                 blok yang diakhiri salah satunya bernilai `()`. \
                 Pakai `match`, operator ternary `cond $ a : b`, atau `return` eksplisit"
            } else {
                ""
            }
        ));
        Val { text: "undef".to_string(), ty: target.clone() }
    }

    /// Konversi angka yang DITULIS pemakai (`x as int`, `true as u8`): pecahan dipotong dan
    /// bool jadi 0/1, sesudah `cast_eksplisit` memeriksa jangkauannya. `coerce` menolak keduanya.
    pub(crate) fn ubah_numerik(&mut self, v: &Val, target: &JrgType) -> Val {
        if v.ty.is_float() && target.is_int() {
            let r = self.fresh("cvt.");
            let instr = if target.is_signed_int() { "fptosi" } else { "fptoui" };
            self.emit(format!("{} = {} {} {} to {}", r, instr, v.ty.llvm_ty(), v.text, target.llvm_ty()));
            return Val { text: r, ty: target.clone() };
        }
        if v.ty == JrgType::Bool && target.is_int() {
            // `bool` sudah `i8`: ke lebar 8 bit cukup ganti label — `zext i8 to i8` ditolak clang.
            if target.int_bits() == Some(8) {
                return Val { text: v.text.clone(), ty: target.clone() };
            }
            let r = self.fresh("cvt.");
            self.emit(format!("{} = zext i8 {} to {}", r, v.text, target.llvm_ty()));
            return Val { text: r, ty: target.clone() };
        }
        self.coerce(v, target)
    }

    /// Indeks array/string/tuple: bilangan bulat saja, dengan kalimat acuan untuk yang lain.
    pub(crate) fn indeks_bulat(&mut self, idx: &Expr, wadah: &str, span: Span) -> Result<Val, String> {
        let iv = self.codegen_expr(idx, Some(&JrgType::int_bawaan()))?;
        if !iv.ty.is_int() && !matches!(iv.ty, JrgType::Never | JrgType::Any) {
            let pesan = crate::interpreter::galat_index::tipe_index_salah(wadah, &iv.ty.nama_typeof());
            self.tempat_tiruan_sesudah(&pesan, span)?;
            return Ok(Val { text: "0".into(), ty: JrgType::lebar_mesin() });
        }
        // Dijenuhkan, bukan dipotong: `a[2^64]` dulu membaca `a[0]`, `a[u64::MAX]` membaca `a[-1]` (AGI-20261120-14).
        let asli = matches!(iv.ty, JrgType::U64 | JrgType::I128 | JrgType::U128).then(|| self.coerce_longgar(&iv, &JrgType::I128));
        let s = self.jenuh_i64(&iv);
        if let Some(w) = asli { self.indeks_lebar = Some((s.text.clone(), w.text)); }
        Ok(s)
    }

    // ── places (lvalues) ────────────────────────────────────────────────

    pub fn get_place(&mut self, e: &Expr) -> Result<(String, JrgType), String> {
        // Dipasang oleh langkah sesudahnya: `e` adalah langkah ANTARA sebuah jalur tulis.
        let antara = std::mem::take(&mut self.tulis_antara);
        match e {
            // `const`/`let` modul dilipat di tempat pakai: nilainya diturunkan ke tempat sementara supaya
            // `NAMA[i]` bisa dibaca (menulis lewat konstanta sudah ditolak parser).
            Expr::Ident(name, _) if self.lookup_local(name).is_none() && !self.var_global.contains_key(&self.k(name))
                && self.tables.consts.contains_key(&self.k(name)) => {
                let v = self.codegen_expr(e, None)?;
                let slot = self.alloca_typed("cst.", &v.ty);
                self.emit(format!("store {} {}, ptr {}", v.ty.llvm_ty(), v.text, slot));
                Ok((slot, v.ty))
            }
            Expr::Ident(name, _) if self.lookup_local(name).is_some_and(|(p, _)| self.bendera_isi.contains_key(&p)) => {
                let (ptr, ty) = self.lookup_local(name).expect("baru diperiksa");
                if !self.tulis_utuh.contains(&(e as *const Expr as usize)) { self.periksa_isi(&ptr); }
                Ok((ptr, ty))
            }
            Expr::Ident(name, _) => self.lookup_local(name)
                .or_else(|| self.var_global.get(&self.k(name)).cloned())
                .ok_or_else(|| {
                    // Lihat catatan di `codegen_expr`: padanan bahasa lain menang
                    // atas kalimat khas situs ini.
                    if crate::interpreter::padanan_bahasa_lain(name).is_some() {
                        return crate::interpreter::pesan_nama_tak_dikenal(name, None);
                    }
                    format!("`{}` bukan variabel yang bisa dialamati", name)
                }),
            Expr::Field { obj, field, span } => {
                self.tulis_antara = true;
                let (optr, oty) = self.get_place(obj)?;
                // `d.c = 30` berarti `d["c"] = 30`, termasuk kalau `c` kunci BARU — dan itu
                // sebabnya ia dialihkan ke lengan `Index` di bawah alih-alih ke …
                if matches!(oty, JrgType::Dict(_) | JrgType::DictCampur(_)) {
                    let kunci = Expr::Index {
                        obj: obj.clone(),
                        idx: Box::new(Expr::Literal(
                            crate::parser::LitKind::Str(field.clone()), *span)),
                        span: *span,
                    };
                    self.tulis_antara = antara;
                    return self.get_place(&kunci);
                }
                // Struct hasil `json::merge`: field-nya kunci di dict isinya.
                if field != super::codegen_gabung::ISI_LEBIH && self.asal_lebih(&oty).is_some() {
                    return self.tempat_lebih(&optr, &oty, super::codegen_gabung::KunciLebih::Field(field), antara, *span);
                }
                self.get_field_place(&optr, &oty, field, *span)
            }
            Expr::Index { obj, idx, span } => {
                self.tulis_antara = true;
                let (optr, oty) = self.get_place(obj)?;
                // Menulis ke dict bisa MENUMBUHKANNYA (kunci baru), dan buffer barunya harus
                // disimpan balik ke tempat asalnya — kalau tidak, `d["baru"] = 1` menulis ke …
                if let JrgType::Dict(vty) = &oty {
                    let vty = (**vty).clone();
                    let d = self.load_place(&optr, &oty);
                    let k = self.kunci_dict(idx, *span)?;
                    if antara { self.wajib_kunci_ada(&d, &k)?; }
                    let (tempat, dbaru) = self.dict_tempat_tulis(&d, &k, *span)?;
                    self.emit(format!("store %JrgDict {}, ptr {}", dbaru.text, optr));
                    return Ok((tempat, vty));
                }
                // Dict bernilai campur.
                if let JrgType::DictCampur(_) = &oty {
                    let d = self.load_place(&optr, &oty);
                    let d = super::codegen_any::samakan_dict(&d);
                    let k = self.kunci_dict(idx, *span)?;
                    if antara { self.wajib_kunci_ada(&d, &k)?; }
                    let (tempat, dbaru) = self.dict_tempat_tulis(&d, &k, *span)?;
                    self.emit(format!("store %JrgDict {}, ptr {}", dbaru.text, optr));
                    return Ok((tempat, JrgType::Any));
                }
                // Tuple ditangani SEBELUM indeksnya diturunkan: elemennya
                // bertipe beda-beda, jadi indeksnya wajib konstan dan
                // diambil dari AST, bukan dari teks operand IR.
                if let JrgType::Tuple(_) = &oty {
                    return self.tempat_elemen_tuple(&optr, &oty, idx, *span);
                }
                if self.asal_lebih(&oty).is_some() {
                    return self.tempat_lebih(&optr, &oty, super::codegen_gabung::KunciLebih::Indeks(idx), antara, *span);
                }
                // `p["x"] = v` atas struct adalah `p.x = v`.
                if let JrgType::Struct(_) = &oty {
                    let k = self.kunci_struct(idx, *span)?;
                    return self.get_field_place(&optr, &oty, &k, *span);
                }
                if !Self::bisa_ditulis_index(&oty) {
                    self.codegen_expr(idx, None)?;
                    let pesan = crate::interpreter::galat_index::tak_bisa_ditulis_lewat_index(&self.nama_acuan(&oty));
                    return self.tempat_tiruan_sesudah(&pesan, *span);
                }
                let wadah = oty.nama_typeof();
                let iv = self.indeks_bulat(idx, &wadah, *span)?;
                self.get_index_place(&optr, &oty, &iv, *span)
            }
            Expr::Unary { op: UnaryOp::Deref, .. } => {
                Err("dereference mentah (`*ptr`) belum didukung backend LLVM".into())
            }
            Expr::Unary { op: UnaryOp::Ref, expr, .. } | Expr::Unary { op: UnaryOp::RefMut, expr, .. } => self.get_place(expr),
            other => {
                let v = self.codegen_expr(other, None)?;
                let ptr = self.spill_to_place(&v);
                Ok((ptr, v.ty))
            }
        }
    }

    pub fn spill_to_place(&mut self, v: &Val) -> String {
        let slot = self.alloca_typed("spill.", &v.ty);
        if v.ty != JrgType::Unit {
            self.emit(format!("store {} {}, ptr {}", v.ty.llvm_ty(), v.text, slot));
        }
        slot
    }

    /// Gagal saat jalan dengan `pesan`, lalu beri tempat tiruan bertag yang tak pernah tercapai.
    fn tempat_tiruan_sesudah(&mut self, pesan: &str, span: Span) -> Result<(String, JrgType), String> {
        let lama = self.span_kini.replace(span);
        let r = self.gagal_sesudah_argumen(pesan, &[]);
        self.span_kini = lama;
        r?;
        Ok((self.alloca_typed("tiruan.", &JrgType::Any), JrgType::Any))
    }

    /// `p[k]` (baca) atas struct dengan kunci teks dari variabel: field dipilih saat jalan — dulu ditolak
    /// saat kompilasi. Hasilnya bertipe field kalau semua setipe, selain itu nilai bertag; field privat
    /// dan kunci yang tidak ada dijawab kalimat acuan.
    fn baca_struct_kunci(&mut self, ptr: &str, oty: &JrgType, idx: &Expr, span: Span) -> Result<Val, String> {
        use super::codegen_konversi::{Cetak, PENANDA};
        let JrgType::Struct(n) = oty else { unreachable!() };
        let layout = self.types.structs.get(n).cloned().ok_or_else(|| format!("struct `{}` tidak dikenal", n))?;
        let kv = self.codegen_expr(idx, Some(&JrgType::Str))?;
        let lama = self.span_kini.replace(span);
        let tipe: Vec<JrgType> = layout.fields.iter().map(|(_, t)| t.tanpa_kotak()).collect();
        let satu = tipe.first().filter(|t| tipe.iter().all(|x| x == *t)).cloned();
        let hasil_ty = satu.clone().unwrap_or(JrgType::Any);
        let hasil = self.alloca_typed("skk.", &hasil_ty);
        let (kp, kl) = self.split_str(&kv);
        self.ensure_extern("declare i32 @jrg_str_eq(ptr, i64, ptr, i64)", "jrg_str_eq");
        let usai = self.fresh_label("skk.usai.");
        let dasar = super::generik::dasar(n).to_string();
        for (f, _) in &layout.fields {
            let ft = self.intern_string(f);
            let (fp, fl) = self.split_str(&ft);
            let (r, c) = (self.fresh("skk."), self.fresh("skk."));
            self.emit(format!("{} = call i32 @jrg_str_eq(ptr {}, i64 {}, ptr {}, i64 {})", r, kp, kl, fp, fl));
            self.emit(format!("{} = icmp ne i32 {}, 0", c, r));
            let (ya, tidak) = (self.fresh_label("skk.ya."), self.fresh_label("skk.lain."));
            self.terminate(format!("br i1 {}, label %{}, label %{}", c, ya, tidak));
            self.start_block(ya);
            match crate::vm::visibilitas::periksa(&dasar, f, self.cur_self_ty.as_deref()) {
                Err(e) => self.panik(&e),
                Ok(()) => {
                    let (fptr, fty) = self.get_field_place(ptr, oty, f, span)?;
                    let v = self.load_place(&fptr, &fty);
                    let v = if satu.is_some() { v } else { self.kotak_any(&v, span)? };
                    self.emit(format!("store {} {}, ptr {}", hasil_ty.llvm_ty(), v.text, hasil));
                    self.terminate(format!("br label %{}", usai));
                }
            }
            self.start_block(tidak);
        }
        let ada: Vec<String> = layout.fields.iter().map(|(f, _)| f.clone()).collect();
        let pesan = crate::interpreter::galat_index::field_hilang(super::modul::tampil(&dasar), PENANDA, &ada);
        self.panik_sisip(&pesan, &Cetak::Teks(kv.clone()));
        self.start_block(usai);
        self.span_kini = lama;
        Ok(self.load_place(&hasil, &hasil_ty))
    }

    /// Kunci `p[k]` atas struct: field-nya harus pasti saat kompilasi, karena tipe tiap field berbeda.
    pub(crate) fn kunci_struct(&self, idx: &Expr, span: Span) -> Result<String, String> {
        match idx {
            Expr::Literal(LitKind::Str(t), _) | Expr::Literal(LitKind::RawStr(t), _) => Ok(t.clone()),
            Expr::Literal(LitKind::Int(v, _), _) => Ok(v.to_string()),
            _ => Err(super::galat::tandai(span,
                "indeks struct di backend LLVM harus teks literal (`p[\"x\"]`), atau tulis `p.x` — \
                 tipe tiap field bisa berbeda, jadi field yang dipilih saat jalan tidak bisa diberi tipe di sini")),
        }
    }

    /// Wadah yang bisa ditulis lewat `[...]`; sisanya gagal saat jalan dengan kalimat acuan.
    pub(crate) fn bisa_ditulis_index(t: &JrgType) -> bool {
        matches!(t, JrgType::Array(_, _) | JrgType::Slice(_) | JrgType::Dict(_) | JrgType::DictCampur(_)
            | JrgType::Tuple(_) | JrgType::Struct(_) | JrgType::Any)
    }

    /// Nama tipe seperti `typeof` acuan menyebutnya (`enum:Option`, `enum:E`).
    pub(crate) fn nama_acuan(&self, oty: &JrgType) -> String {
        match oty {
            JrgType::Enum(n) => format!("enum:{}", if self.option_args.contains_key(n) { "Option".to_string() }
                else if self.result_args.contains_key(n) { "Result".to_string() }
                else { super::modul::tampil(super::generik::dasar(n)).to_string() }),
            _ => oty.nama_typeof(),
        }
    }

    /// Tipe yang tidak punya field sama sekali: menulis `.f` ke sana gagal saat jalan.
    pub(crate) fn bukan_pemilik_field(t: &JrgType) -> bool {
        matches!(t, JrgType::Unit | JrgType::Bool | JrgType::Rune | JrgType::Str | JrgType::Array(_, _)
            | JrgType::Slice(_) | JrgType::Enum(_) | JrgType::Chan(_))
            || matches!(t.nama_typeof().as_str(), "int" | "float")
    }

    /// Nama handle pustaka (`Ptr`, `Future`, `Task`), kalau tipe ini memegangnya secara statis.
    pub(crate) fn nama_handle_pustaka(t: &JrgType) -> Option<&'static str> {
        match t {
            JrgType::Struct(n) => crate::interpreter::galat_index::HANDLE_PUSTAKA.iter().copied().find(|h| *h == n.as_str()),
            JrgType::Masa(_, false) => Some("Future"),
            JrgType::Masa(_, true) => Some("Task"),
            _ => None,
        }
    }

    /// Alamat sasaran penugasan: menulis ke field sebuah handle pustaka ditolak saat jalan.
    pub(crate) fn tempat_tulis(&mut self, t: &Expr) -> Result<(String, JrgType), String> {
        match t {
            // `.len`/`.is_empty` cuma field BACA atas teks/larik: menulisnya dulu menimpa panjang internal `%JrgSlice`/
            // `%JrgStr`, lalu pemeriksaan batas membaca panjang palsu — OOB baca/tulis (AGI-20261119-48).
            Expr::Field { obj, field, span } if matches!(field.as_str(), "len" | "is_empty")
                && matches!(self.tipe_jalur(obj), Some(JrgType::Str | JrgType::Slice(_) | JrgType::Array(..))) => {
                let ty = self.tipe_jalur(obj).unwrap();
                self.tulis_antara = true;
                let _ = self.get_place(obj)?;
                return self.tempat_tiruan_sesudah(
                    &crate::interpreter::galat_index::bukan_pemilik_field(&ty.nama_typeof(), field), *span);
            }
            Expr::Field { obj, field, span } => {
                if let Some(h) = self.tipe_jalur(obj).and_then(|ty| Self::nama_handle_pustaka(&ty)) {
                    self.tulis_antara = true;
                    let _ = self.get_place(obj)?;
                    return self.tempat_tiruan_sesudah(
                        &crate::interpreter::galat_index::tulis_handle(h, field), *span);
                }
            }
            Expr::Index { obj, idx, span } => {
                if let Some(h) = self.tipe_jalur(obj).and_then(|ty| Self::nama_handle_pustaka(&ty)) {
                    let k = self.kunci_struct(idx, *span)?;
                    self.tulis_antara = true;
                    let _ = self.get_place(obj)?;
                    return self.tempat_tiruan_sesudah(
                        &crate::interpreter::galat_index::tulis_handle(h, &k), *span);
                }
            }
            _ => {}
        }
        // Galat di tempat tulis (`a[9] = 5` di luar batas) menunjuk sasarannya seperti acuan, bukan seluruh pernyataan.
        let lama = match t { Expr::Index { span, .. } => Some(self.masuk_span(*span)), _ => None };
        let r = self.get_place(t);
        if let Some(l) = lama { self.pulih_span(l); }
        r
    }

    pub(crate) fn get_field_place(&mut self, optr: &str, oty: &JrgType, field: &str, span: Span) -> Result<(String, JrgType), String> {
        match oty {
            JrgType::Struct(name) => {
                let layout = self.types.structs.get(name).cloned()
                    .ok_or_else(|| format!("struct `{}` tidak dikenal", name))?;
                // Namanya METHOD, bukan field: kalimatnya satu definisi dengan
                // dua mesin acuan, karena `P` MEMANG punya `dua` — cuma bukan field.
                if layout.field_index(field).is_none()
                    && self.tables.find_method(name, field).is_some() {
                    return Err(crate::llvm::galat::tandai(span,
                        crate::interpreter::galat_index::metode_tanpa_kurung(name, field)));
                }
                let Some(idx) = layout.field_index(field) else {
                    let nama: Vec<&str> = layout.fields.iter().map(|(f, _)| f.as_str()).collect();
                    let saran = crate::diag::saran_nama_terdekat(field, nama.into_iter());
                    return Err(crate::llvm::galat::tandai(span, crate::interpreter::galat_index::field_tak_dideklarasikan(
                        super::modul::tampil(super::generik::dasar(name)), field, saran.as_deref())));
                };
                // Satu pintu untuk BACA dan TULIS: `codegen_field` dan jalur target
                // penugasan dua-duanya lewat sini, jadi penegakan visibilitas tidak bisa …
                if !self.baca_semua_field {
                    crate::vm::visibilitas::periksa(super::generik::dasar(name), field, self.cur_self_ty.as_deref())
                        .map_err(|e| crate::llvm::galat::tandai(span, e))?;
                }
                let fty = layout.fields[idx].1.clone();
                let r = self.fresh("fld.");
                self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 {}", r, oty.llvm_ty(), optr, idx));
                if let JrgType::Kotak(t) = fty { return Ok((self.isi_kotak(&r), *t)); }
                Ok((r, fty))
            }
            JrgType::Tuple(ts) => {
                let idx: usize = field.parse().map_err(|_| format!("field tuple `.{}` tidak valid", field))?;
                if idx >= ts.len() { return Err(format!("[{}:{}] index tuple `.{}` di luar jangkauan", span.lo.0, span.hi.0, idx)); }
                let fty = ts[idx].clone();
                let r = self.fresh("tfld.");
                self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 {}", r, oty.llvm_ty(), optr, idx));
                Ok((r, fty))
            }
            JrgType::Slice(_) if field == "len" => {
                let r = self.fresh("slenf.");
                self.emit(format!("{} = getelementptr %JrgSlice, ptr {}, i32 0, i32 1", r, optr));
                Ok((r, JrgType::lebar_mesin()))
            }
            JrgType::Str if field == "len" => {
                let r = self.fresh("strlenf.");
                self.emit(format!("{} = getelementptr %JrgStr, ptr {}, i32 0, i32 1", r, optr));
                Ok((r, JrgType::lebar_mesin()))
            }
            JrgType::Sinkron(k) if crate::sinkron::metode_ada(if *k { "mutex" } else { "atomic" }, field) =>
                Err(crate::llvm::galat::tandai(span,
                    crate::interpreter::galat_index::metode_tanpa_kurung(&oty.nama_typeof(), field))),
            // Menulis `.f` ke yang bukan struct/dict: gagal SAAT JALAN dengan kalimat acuan; tempatnya tiruan.
            t if Self::bukan_pemilik_field(t) => self.tempat_tiruan_sesudah(
                &crate::interpreter::galat_index::bukan_pemilik_field(&oty.nama_typeof(), field), span),
            _ => Err(format!("[{}:{}] tidak bisa akses field `.{}` pada tipe `{}`", span.lo.0, span.hi.0, field, oty.display_name())),
        }
    }

    /// Nilai indeks yang bisa dipastikan saat KOMPILASI, kalau ada.
    pub(crate) fn indeks_konstan(e: &Expr) -> Option<i64> {
        match e {
            Expr::Literal(LitKind::Int(v, _), _) => i64::try_from(*v).ok(),
            Expr::Unary { op: UnaryOp::Neg, expr, .. } => Self::indeks_konstan(expr).map(|v| -v),
            _ => None,
        }
    }

    /// Alamat sebuah elemen tuple.
    pub(crate) fn tempat_elemen_tuple(&mut self, optr: &str, oty: &JrgType, idx: &Expr, span: Span) -> Result<(String, JrgType), String> {
        let JrgType::Tuple(elems) = oty else {
            return Err(super::galat::tandai(span, "bukan tuple"));
        };
        let n = elems.len() as i64;

        let Some(raw) = Self::indeks_konstan(idx) else {
            // Elemen setipe: tata letaknya sama dengan `[n x T]`, jadi tempatnya dihitung saat jalan.
            if let Some(t) = elems.first().filter(|t| elems.iter().all(|e| e == *t)).cloned() {
                let iv = self.indeks_bulat(idx, "tuple", span)?;
                let ix = self.emit_bounds_check_const(&iv, n, ("tuple", "elemen"));
                let r = self.fresh("tidx.");
                self.emit(format!("{} = getelementptr [{} x {}], ptr {}, i64 0, i64 {}", r, n, t.llvm_ty(), optr, ix.text));
                return Ok((r, t));
            }
            return Err(super::galat::tandai(span, format!(
                "index tuple harus berupa angka yang sudah pasti saat kompilasi\n\
                 bantuan: pakai angka langsung, mis. `t[0]`\n\
                 catatan: elemen tuple boleh bertipe berbeda-beda (`{}`), jadi tipe \
                 hasil `t[i]` tidak bisa ditentukan kalau `i` baru diketahui saat \
                 program jalan — interpreter bisa karena nilainya bertag, backend ini tidak",
                oty.display_name()
            )));
        };

        let i = if raw < 0 { raw + n } else { raw };
        if i < 0 || i >= n {
            let pesan = crate::interpreter::Interpreter::oob_msg("tuple", "elemen", raw as i128, n as usize);
            return self.tempat_tiruan_sesudah(&pesan, span);
        }

        let r = self.fresh("tidx.");
        self.emit(format!(
            "{} = getelementptr {}, ptr {}, i32 0, i32 {}",
            r, oty.llvm_ty(), optr, i
        ));
        Ok((r, elems[i as usize].clone()))
    }

    /// `t[i]` atas tuple berelemen beda tipe dengan `i` dari variabel: dipilih saat jalan, hasilnya
    /// nilai bertag — dulu ditolak saat kompilasi. Menulis lewat bentuk ini tetap ditolak.
    fn baca_tuple_campur(&mut self, ptr: &str, oty: &JrgType, idx: &Expr, span: Span) -> Result<Val, String> {
        let JrgType::Tuple(es) = oty else { unreachable!() };
        let es = es.clone();
        let iv = self.indeks_bulat(idx, "tuple", span)?;
        let ix = self.emit_bounds_check_const(&iv, es.len() as i64, ("tuple", "elemen"));
        let hasil = self.alloca_typed("tcm.", &JrgType::Any);
        let usai = self.fresh_label("tcm.usai.");
        let label: Vec<String> = es.iter().map(|_| self.fresh_label("tcm.e.")).collect();
        let kasus: Vec<String> = label.iter().enumerate().map(|(i, l)| format!("i64 {}, label %{}", i, l)).collect();
        self.terminate(format!("switch i64 {}, label %{} [ {} ]", ix.text, usai, kasus.join(" ")));
        for (i, (t, l)) in es.iter().zip(&label).enumerate() {
            self.start_block(l.clone());
            let ep = self.fresh("tcm.p.");
            self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 {}", ep, oty.llvm_ty(), ptr, i));
            let v = self.load_place(&ep, t);
            let k = self.kotak_any(&v, span)?;
            self.emit(format!("store %JrgAny {}, ptr {}", k.text, hasil));
            self.terminate(format!("br label %{}", usai));
        }
        self.start_block(usai);
        Ok(self.load_place(&hasil, &JrgType::Any))
    }

    pub(crate) fn get_index_place(&mut self, optr: &str, oty: &JrgType, iv: &Val, span: Span) -> Result<(String, JrgType), String> {
        match oty {
            JrgType::Array(elem, n) => {
                let ix = self.emit_bounds_check_const(iv, *n as i64, ("array", "elemen"));
                let r = self.fresh("aidx.");
                self.emit(format!("{} = getelementptr {}, ptr {}, i64 0, i64 {}", r, oty.llvm_ty(), optr, ix.text));
                Ok((r, (**elem).clone()))
            }
            JrgType::Slice(elem) => {
                let pfield = self.fresh("splc.");
                self.emit(format!("{} = getelementptr %JrgSlice, ptr {}, i32 0, i32 0", pfield, optr));
                let dataptr = self.fresh("sdata.");
                self.emit(format!("{} = load ptr, ptr {}", dataptr, pfield));
                let lfield = self.fresh("sllf.");
                self.emit(format!("{} = getelementptr %JrgSlice, ptr {}, i32 0, i32 1", lfield, optr));
                let lenv = self.fresh("slen2.");
                self.emit(format!("{} = load i64, ptr {}", lenv, lfield));
                let ix = self.emit_bounds_check_dyn(iv, &lenv, ("array", "elemen"));
                let r = self.fresh("sidx.");
                self.emit(format!("{} = getelementptr {}, ptr {}, i64 {}", r, elem.llvm_ty(), dataptr, ix.text));
                Ok((r, (**elem).clone()))
            }
            _ => Err(format!("[{}:{}] tidak bisa indexing pada tipe `{}`", span.lo.0, span.hi.0, oty.display_name())),
            // Str ditangani di `codegen_index`, bukan di sini: hasilnya sebuah
            // `rune` yang dihitung, bukan sebuah ALAMAT — jadi ia tidak punya
            // "tempat", dan itu juga alasan `s[0] = 'x'` tidak sah.
        }
    }

    /// Interning dua kata yang dipakai pesan batas: jenis koleksinya dan
    /// satuan isinya. Dikembalikan sebagai (ptr, len, ptr, len).
    pub(crate) fn teks_jenis(&mut self, jenis: (&str, &str)) -> (String, String, String, String) {
        let a = self.intern_string(jenis.0);
        let (ap, al) = self.split_str(&a);
        let b = self.intern_string(jenis.1);
        let (bp, bl) = self.split_str(&b);
        (ap, al, bp, bl)
    }

    pub(crate) fn emit_bounds_check_const(&mut self, iv: &Val, len_const: i64, jenis: (&str, &str)) -> Val {
        let lenv = Val { text: len_const.to_string(), ty: JrgType::lebar_mesin() };
        self.emit_index_norm_check(iv, &lenv, jenis)
    }

    pub(crate) fn emit_bounds_check_dyn(&mut self, iv: &Val, len_reg: &str, jenis: (&str, &str)) -> Val {
        let lenv = Val { text: len_reg.to_string(), ty: JrgType::lebar_mesin() };
        self.emit_index_norm_check(iv, &lenv, jenis)
    }

    /// Normalkan indeks negatif, lalu periksa batasnya.
    pub(crate) fn emit_index_norm_check(&mut self, iv: &Val, lenv: &Val, jenis: (&str, &str)) -> Val {
        // ── jalur konstan: dihitung saat KOMPILASI ────────────────────────
        let idx_konst = iv.text.parse::<i64>().ok();
        let len_konst = lenv.text.parse::<i64>().ok();

        if let (Some(i), Some(n)) = (idx_konst, len_konst) {
            let ternorm = if i < 0 { i + n } else { i };
            if ternorm >= 0 && ternorm < n {
                return Val { text: ternorm.to_string(), ty: JrgType::lebar_mesin() };
            }
            // Di luar batas dan sudah pasti: panik tanpa cabang.
            let (jp, jl, sp, sl) = self.teks_jenis(jenis);
            self.ensure_extern(
                "declare void @jrg_panic_index_oob_jenis(i64, i64, ptr, i64, ptr, i64) cold nounwind noreturn",
                "jrg_panic_index_oob_jenis",
            );
            self.emit(format!(
                "call void @jrg_panic_index_oob_jenis(i64 {}, i64 {}, ptr {}, i64 {}, ptr {}, i64 {})",
                i, n, jp, jl, sp, sl));
            self.terminate("unreachable".to_string());
            let lanjut = self.fresh_label("oobkonst.");
            self.start_block(lanjut);
            return Val { text: "0".to_string(), ty: JrgType::lebar_mesin() };
        }

        // Indeks konstan TAK NEGATIF atas panjang dinamis (slice): tidak
        // perlu normalisasi, cukup batas atasnya.
        let sudah_positif = matches!(idx_konst, Some(i) if i >= 0);

        let ix_norm = if sudah_positif {
            iv.text.clone()
        } else {
            let neg = self.fresh("ixneg.");
            self.emit(format!("{} = icmp slt i64 {}, 0", neg, iv.text));
            let plus = self.fresh("ixadd.");
            self.emit(format!("{} = add i64 {}, {}", plus, iv.text, lenv.text));
            let norm = self.fresh("ixn.");
            self.emit(format!("{} = select i1 {}, i64 {}, i64 {}", norm, neg, plus, iv.text));
            norm
        };

        // SATU perbandingan untuk dua syarat sekaligus.
        let bad = self.fresh("bcoob.");
        self.emit(format!("{} = icmp uge i64 {}, {}", bad, ix_norm, lenv.text));
        let badlbl = self.fresh_label("oob.");
        let oklbl = self.fresh_label("idxok.");
        self.terminate_unlikely_true(&bad, &badlbl, &oklbl);
        self.start_block(badlbl);
        let (jp, jl, sp, sl) = self.teks_jenis(jenis);
        let lebar = self.indeks_lebar.clone().filter(|(t, _)| *t == iv.text).map(|(_, w)| w);
        if let Some(w) = lebar {
            let (lo, hs, hi) = (self.fresh("ixw."), self.fresh("ixw."), self.fresh("ixw."));
            self.emit(format!("{} = trunc i128 {} to i64", lo, w));
            self.emit(format!("{} = lshr i128 {}, 64", hs, w));
            self.emit(format!("{} = trunc i128 {} to i64", hi, hs));
            self.ensure_extern(
                "declare void @jrg_panic_index_oob_lebar(i64, i64, i64, ptr, i64, ptr, i64) cold nounwind noreturn",
                "jrg_panic_index_oob_lebar",
            );
            self.emit(format!(
                "call void @jrg_panic_index_oob_lebar(i64 {}, i64 {}, i64 {}, ptr {}, i64 {}, ptr {}, i64 {})",
                lo, hi, lenv.text, jp, jl, sp, sl));
        } else {
            self.ensure_extern(
                "declare void @jrg_panic_index_oob_jenis(i64, i64, ptr, i64, ptr, i64) cold nounwind noreturn",
                "jrg_panic_index_oob_jenis",
            );
            self.emit(format!(
                "call void @jrg_panic_index_oob_jenis(i64 {}, i64 {}, ptr {}, i64 {}, ptr {}, i64 {})",
                iv.text, lenv.text, jp, jl, sp, sl));
        }
        self.terminate("unreachable".to_string());
        self.start_block(oklbl);
        return Val { text: ix_norm, ty: JrgType::lebar_mesin() };
    }

    pub(crate) fn emit_slice_bounds_check(&mut self, lo: &Val, hi: &Val, len_reg: &str) -> (Val, Val) {
        let norm = |cg: &mut Self, v: &Val, tag: &str| -> Val {
            let neg = cg.fresh(&format!("sn{}.", tag));
            cg.emit(format!("{} = icmp slt i64 {}, 0", neg, v.text));
            let plus = cg.fresh(&format!("sa{}.", tag));
            cg.emit(format!("{} = add i64 {}, {}", plus, v.text, len_reg));
            let out = cg.fresh(&format!("sv{}.", tag));
            cg.emit(format!("{} = select i1 {}, i64 {}, i64 {}", out, neg, plus, v.text));
            Val { text: out, ty: JrgType::lebar_mesin() }
        };
        let lo_n = norm(self, lo, "lo");
        let hi_n = norm(self, hi, "hi");

        let lo_neg = self.fresh("sblo.");
        self.emit(format!("{} = icmp slt i64 {}, 0", lo_neg, lo_n.text));
        let hi_neg = self.fresh("sbhi.");
        self.emit(format!("{} = icmp slt i64 {}, 0", hi_neg, hi_n.text));
        let reversed = self.fresh("sbrev.");
        self.emit(format!("{} = icmp sgt i64 {}, {}", reversed, lo_n.text, hi_n.text));
        let too_big = self.fresh("sbbig.");
        self.emit(format!("{} = icmp sgt i64 {}, {}", too_big, hi_n.text, len_reg));
        let invalid_start = self.fresh("sbor.");
        self.emit(format!("{} = or i1 {}, {}", invalid_start, lo_neg, hi_neg));
        let invalid_range = self.fresh("sbor.");
        self.emit(format!("{} = or i1 {}, {}", invalid_range, reversed, too_big));
        let invalid = self.fresh("sbor.");
        self.emit(format!("{} = or i1 {}, {}", invalid, invalid_start, invalid_range));

        let bad = self.fresh_label("sliceoob.");
        let ok = self.fresh_label("sliceok.");
        self.terminate_unlikely_true(&invalid, &bad, &ok);
        self.start_block(bad);
        self.ensure_extern(
            "declare void @jrg_panic_slice_oob(i64, i64, i64) cold nounwind noreturn",
            "jrg_panic_slice_oob",
        );
        self.emit(format!(
            "call void @jrg_panic_slice_oob(i64 {}, i64 {}, i64 {})",
            lo.text, hi.text, len_reg
        ));
        self.terminate("unreachable".to_string());
        self.start_block(ok);
        (lo_n, hi_n)
    }

    // ── rvalue field/index/slice ─────────────────────────────────────────

    pub fn codegen_field(&mut self, obj: &Expr, field: &str, span: Span) -> Result<Val, String> {
        // `d.a` pada sebuah dict berarti `d["a"]`, dan keduanya memang satu hal yang
        // sama — diukur di interpreter dan VM, yang menjawab sama untuk keduanya.
        if matches!(self.peek_expr_type(obj),
                    Some(JrgType::Dict(_)) | Some(JrgType::DictCampur(_)))
        {
            self.catat_pesan_field_dict(field, span);
            let kunci = Expr::Literal(crate::parser::LitKind::Str(field.to_string()), span);
            return self.codegen_index(obj, &kunci, span);
        }
        // `d.a.b` atas nilai bertag dari jembatan: `d.a` tidak punya alamat, jadi dibaca sebagai NILAI.
        let (ptr, oty) = if self.basis_bertag(obj) {
            let v = self.codegen_expr(obj, None)?;
            (self.spill_to_place(&v), v.ty)
        } else { self.get_place(obj)? };
        if oty == JrgType::Any {
            let v = self.load_place(&ptr, &oty);
            return self.field_titipan(&v, field, span);
        }
        // Isi dalam `Future`/`Task` (`t._ch`) adalah tata letak mesin acuan, bukan bagian bahasa: sengaja tidak ditiru.
        if let JrgType::Masa(_, tugas) = &oty {
            return Err(crate::llvm::galat::tandai(span, format!(
                "`.{}` adalah isi dalam `{}` milik mesin acuan, bukan bagian bahasa — backend LLVM sengaja tidak \
                 menirunya\nbantuan: ambil hasilnya lewat `{}`", field,
                if *tugas { "Task" } else { "Future" }, if *tugas { "task::join(t)" } else { "future::await(f)" })));
        }
        if field != super::codegen_gabung::ISI_LEBIH && self.asal_lebih(&oty).is_some() {
            return self.baca_lebih(&ptr, &oty, super::codegen_gabung::KunciLebih::Field(field), span);
        }
        // Field yang tidak ada, di jalur BACA: kalimat method/field acuan (jalur tulis punya kalimatnya sendiri).
        if let JrgType::Struct(n) = &oty {
            let tak_ada = self.types.structs.get(n).is_some_and(|l| l.field_index(field).is_none());
            if tak_ada && self.tables.find_method(n, field).is_none() {
                if let Some(p) = self.pesan_tak_punya(&oty, field) { return Err(crate::llvm::galat::tandai(span, p)); }
            }
        }
        // Dict yang tipenya baru terbaca sesudah diturunkan (`jawa::stats().alive_total`): sama, `d["a"]`.
        if matches!(oty, JrgType::Dict(_) | JrgType::DictCampur(_)) {
            self.catat_pesan_field_dict(field, span);
            let o = self.lokal_sementara(ptr, oty, span);
            let kunci = Expr::Literal(crate::parser::LitKind::Str(field.to_string()), span);
            return self.codegen_index(&o, &kunci, span);
        }
        if let Some(r) = self.field_bukan_struct(&ptr, &oty, field, span) { return r; }
        let (fptr, fty) = self.get_field_place(&ptr, &oty, field, span)?;
        Ok(self.load_place(&fptr, &fty))
    }

    /// `x.f` atau `x[k]` yang bertipe nilai bertag: tidak punya alamat, cuma nilai (jalur BACA saja).
    fn basis_bertag(&mut self, obj: &Expr) -> bool {
        match obj {
            Expr::Field { obj: o, .. } | Expr::Index { obj: o, .. } => {
                // `f(..)?` atas builtin jembatan menjawab nilai bertag; penduga tipenya tidak melihat ke sana.
                let jembatan = matches!(o.as_ref(), Expr::Propagate { expr, .. }
                    if matches!(expr.as_ref(), Expr::Call { func, .. }
                        if matches!(func.as_ref(), Expr::PathExpr { segments, .. }
                            if segments.iter().rev().nth(1).is_some_and(|ns| super::codegen_jembatan::ns_jembatan(ns)))));
                jembatan || self.peek_expr_type(o) == Some(JrgType::Any) || self.basis_bertag(o)
            }
            _ => false,
        }
    }

    /// `x.nama` dibaca atas nilai yang bukan struct, seperti `eval_field` acuan: `len`/`is_empty`
    /// teks dan array dijawab, method tanpa `()` ditolak saat jalan, sisanya lewat pintu method.
    fn field_bukan_struct(&mut self, ptr: &str, oty: &JrgType, field: &str, span: Span) -> Option<Result<Val, String>> {
        use crate::interpreter::galat_index as gi;
        let tname = match oty {
            JrgType::Struct(_) | JrgType::Sinkron(_) | JrgType::Any => return None,
            JrgType::Tuple(ts) => {
                let pesan = match field.parse::<i128>() {
                    Ok(ix) if ix >= 0 && (ix as usize) < ts.len() => return None,
                    Ok(ix) => crate::interpreter::Interpreter::oob_msg("tuple", "elemen", ix, ts.len()),
                    Err(_) => format!("`.{}` bukan index tuple yang sah — setelah titik harus angka bulat, \
                                       mis. `.0` untuk elemen pertama", field),
                };
                return Some(self.gagal_sesudah_argumen(&pesan, &[]));
            }
            _ => self.nama_acuan(oty),
        };
        let o = self.lokal_sementara(ptr.to_string(), oty.clone(), span);
        if gi::pseudo_field(&tname, field) {
            return Some(self.codegen_method(&o, field, &[], None, span));
        }
        let tipe = tname.rsplit(':').next().unwrap_or(&tname).to_string();
        let pemakai = matches!(oty, JrgType::Enum(n) if self.tables.find_method(n, field).is_some());
        let bawaan = gi::ns_metode_bawaan(&tname).is_some_and(|ns| crate::vm::ada_builtin(&format!("{}::{}", ns, field)));
        if pemakai || bawaan {
            return Some(self.gagal_sesudah_argumen(&gi::metode_tanpa_kurung(&tipe, field), &[]));
        }
        Some(self.codegen_method(&o, field, &[], None, span))
    }

    /// Kalimat acuan `d.k` atas dict (`Interpreter` metode.rs): saran dari method `dict::`, kuncinya diisi runtime.
    fn catat_pesan_field_dict(&mut self, field: &str, span: Span) {
        let calon = crate::interpreter::calon_method("dict");
        let saran = crate::diag::saran_nama_terdekat(field, calon.iter().map(|s| s.as_str()));
        let utuh = crate::interpreter::pesan_method_tak_ada("dict", field, "\u{0}", saran.as_deref());
        let (a, b) = utuh.split_once('\u{0}').expect("penanda kunci");
        self.pesan_field_dict.insert((span.lo.0, span.hi.0), (a.to_string(), b.to_string()));
    }

    /// Tipe yang dicatat untuk `d["kunci"]` ketika `d` sebuah dict bernilai
    /// campur dan kuncinya TERTULIS.
    pub(crate) fn peek_tipe_dict_campur(&mut self, e: &Expr) -> Option<JrgType> {
        let Expr::Index { obj, idx, .. } = e else { return None };
        let kunci = match &**idx {
            Expr::Literal(crate::parser::LitKind::Str(t), _)
            | Expr::Literal(crate::parser::LitKind::RawStr(t), _) => t.clone(),
            _ => return None,
        };
        let (_, oty) = self.get_place(obj).ok()?;
        let JrgType::DictCampur(tabel) = oty else { return None };
        tabel.iter().find(|(n, _)| *n == kunci).map(|(_, t)| t.clone())
    }

    /// `o.f` dibaca sebagai nilai: `o` bertag (tanpa alamat field), atau bukan tempat sama sekali.
    pub(crate) fn field_dibaca_nilai(&mut self, o: &Expr) -> bool {
        !matches!(o, Expr::Ident(..) | Expr::Field { .. } | Expr::Index { .. } | Expr::Unary { .. })
            || self.peek_expr_type(o) == Some(JrgType::Any)
    }

    pub fn codegen_index(&mut self, obj: &Expr, idx: &Expr, span: Span) -> Result<Val, String> {
        // String tidak lewat `get_place`: nilainya `%JrgStr` (ptr+len), dan `s[i]`
        // menghasilkan sebuah `rune` yang DIHITUNG, bukan alamat yang dibaca.
        let obj_ty = self.peek_expr_type(obj);
        if let Some(JrgType::Vektor(n)) = obj_ty { return self.baca_lajur(obj, idx, n, span); }
        if matches!(obj_ty, Some(JrgType::Str)) {
            let sv = self.codegen_expr(obj, Some(&JrgType::Str))?;
            let iv = self.indeks_bulat(idx, "string", span)?;
            return self.karakter_string(&sv, &iv);
        }

        // `req.params["id"]` atas nilai bertag: field-nya dibaca sebagai NILAI (titipan), karena
        // nilai bertag tidak punya alamat field — ini jalur baca, jadi tidak ada tulisan yang hilang.
        let field_bertag = matches!(obj, Expr::Field { obj: o, .. } if self.field_dibaca_nilai(o))
            || self.basis_bertag(obj);
        let (ptr, oty) = if field_bertag {
            let v = self.codegen_expr(obj, None)?;
            (self.spill_to_place(&v), v.ty)
        } else { self.get_place(obj)? };
        if self.asal_lebih(&oty).is_some() {
            return self.baca_lebih(&ptr, &oty, super::codegen_gabung::KunciLebih::Indeks(idx), span);
        }
        if let JrgType::Vektor(n) = oty {
            let v = self.load_place(&ptr, &oty);
            return self.baca_lajur_nilai(&v, idx, n, span);
        }
        // Dict: kuncinya string, dan hasilnya nilai — bukan alamat, karena
        // pasangannya dicari saat jalan.
        if let JrgType::Dict(_) = &oty {
            let d = self.load_place(&ptr, &oty);
            let k = self.kunci_dict(idx, span)?;
            return self.dict_baca(&d, &k, span);
        }
        // Dict bernilai campur tipe.
        if oty == JrgType::Any {
            let kotak = self.load_place(&ptr, &oty);
            // Tanpa tipe yang diingat: kunci teks berarti dict bertag, selain itu array bertag —
            // dan isi yang bukan itu gagal saat jalan.
            let kunci_teks = matches!(idx, Expr::Literal(crate::parser::LitKind::Str(_), _)
                | Expr::Literal(crate::parser::LitKind::RawStr(_), _))
                || self.peek_expr_type(idx) == Some(JrgType::Str);
            let dalam = self.peek_tipe_dict_campur(obj).unwrap_or_else(|| {
                if kunci_teks { JrgType::Dict(Box::new(JrgType::Any)) }
                else { JrgType::Slice(Box::new(JrgType::Any)) }
            });
            // Dict tanpa tipe yang diingat: isinya bisa juga titipan milik `jrgc` (`req.params`).
            if dalam == JrgType::Dict(Box::new(JrgType::Any)) && kunci_teks {
                let k = self.kunci_dict(idx, span)?;
                let w = self.fresh("ixt.");
                self.emit(format!("{} = extractvalue %JrgAny {}, 0", w, kotak.text));
                // Tag 9: titipan milik `jrgc` (`jembatan/src/lib.rs`, `TAG_TITIPAN`).
                let w8 = self.fresh("ixt.");
                self.emit(format!("{} = and i32 {}, 255", w8, w));
                let c = self.fresh("ixt.");
                self.emit(format!("{} = icmp eq i32 {}, 9", c, w8));
                let (lt, ld, lz) = (self.fresh_label("ixt.titip."), self.fresh_label("ixt.dict."), self.fresh_label("ixt.akhir."));
                self.terminate(format!("br i1 {}, label %{}, label %{}", c, lt, ld));
                self.start_block(lt.clone());
                let a = self.indeks_titipan(&kotak, &k, span)?;
                let lt_akhir = self.cur_label.clone();
                self.terminate(format!("br label %{}", lz));
                self.start_block(ld);
                let nilai = self.buka_any(&kotak, &dalam, span)?;
                let tempat = self.spill_to_place(&nilai);
                let d = self.load_place(&tempat, &dalam);
                let b = self.dict_baca(&d, &k, span)?;
                let b = self.coerce(&b, &JrgType::Any);
                let ld_akhir = self.cur_label.clone();
                self.terminate(format!("br label %{}", lz));
                self.start_block(lz);
                let r = self.fresh("ixt.");
                self.emit(format!("{} = phi %JrgAny [ {}, %{} ], [ {}, %{} ]", r, a.text, lt_akhir, b.text, ld_akhir));
                return Ok(Val { text: r, ty: JrgType::Any });
            }
            let nilai = self.buka_any(&kotak, &dalam, span)?;
            let tempat = self.spill_to_place(&nilai);
            if let JrgType::Dict(_) = &dalam {
                let d = self.load_place(&tempat, &dalam);
                let k = self.kunci_dict(idx, span)?;
                return self.dict_baca(&d, &k, span);
            }
            // Indeks pecahan atas array bertag gagal SAAT JALAN dengan kalimat acuan, seperti array biasa.
            let iv = self.indeks_bulat(idx, &dalam.nama_typeof(), span)?;
            let (tp, tt) = self.get_index_place(&tempat, &dalam, &iv, span)?;
            return Ok(self.load_place(&tp, &tt));
        }
        if let JrgType::DictCampur(tabel) = &oty {
            let tabel = tabel.clone();
            let d = self.load_place(&ptr, &oty);
            let d = Val { text: d.text, ty: JrgType::Dict(Box::new(JrgType::Any)) };
            let k = self.kunci_dict(idx, span)?;
            let hasil = self.dict_baca(&d, &k, span)?;
            let tertulis = match idx {
                Expr::Literal(crate::parser::LitKind::Str(t), _)
                | Expr::Literal(crate::parser::LitKind::RawStr(t), _) => Some(t.clone()),
                _ => None,
            };
            // Tipe statis kunci cuma PETUNJUK: `d["a"] = <tipe lain>` menimpa nilainya dengan kotak bertag lain
            // tanpa mengubah tipe variabel. Membuka skalar tanpa memeriksa tag membocorkan pointer/byte mentah
            // (AGI-20261118-02), jadi lewat `buka_terperiksa` — cocok = nilainya, beda = gagal keras bernama tipe asli.
            return match tertulis.and_then(|t| tabel.iter().find(|(n, _)| *n == t).cloned()) {
                Some((_, ty)) => match self.buka_terperiksa(&hasil, &ty) {
                    Some(v) => Ok(v),
                    None => self.buka_any(&hasil, &ty, span),
                },
                None => Ok(hasil),
            };
        }
        if let JrgType::Str = &oty {
            let sv = self.load_place(&ptr, &oty);
            let iv = self.indeks_bulat(idx, "string", span)?;
            return self.karakter_string(&sv, &iv);
        }
        if let JrgType::Tuple(es) = &oty {
            let campur = es.iter().any(|e| *e != es[0]);
            if campur && Self::indeks_konstan(idx).is_none() {
                return self.baca_tuple_campur(&ptr, &oty, idx, span);
            }
            let (eptr, ety) = self.tempat_elemen_tuple(&ptr, &oty, idx, span)?;
            return Ok(self.load_place(&eptr, &ety));
        }
        if let JrgType::Struct(n) = &oty {
            let k = match self.kunci_struct(idx, span) {
                Ok(k) => k,
                Err(_) if self.peek_expr_type(idx) == Some(JrgType::Str) => return self.baca_struct_kunci(&ptr, &oty, idx, span),
                Err(g) => return Err(g),
            };
            let layout = self.types.structs.get(n).cloned().ok_or_else(|| format!("struct `{}` tidak dikenal", n))?;
            if layout.field_index(&k).is_none() {
                let ada: Vec<String> = layout.fields.iter().map(|(f, _)| f.clone()).collect();
                let pesan = crate::interpreter::galat_index::field_hilang(
                    super::modul::tampil(super::generik::dasar(n)), &k, &ada);
                self.tempat_tiruan_sesudah(&pesan, span)?;
                return Ok(Val::unit());
            }
            let (fptr, fty) = self.get_field_place(&ptr, &oty, &k, span)?;
            return Ok(self.load_place(&fptr, &fty));
        }
        if !matches!(oty, JrgType::Array(_, _) | JrgType::Slice(_)) {
            self.codegen_expr(idx, None)?;
            let pesan = crate::interpreter::galat_index::bukan_wadah(&self.nama_acuan(&oty));
            self.tempat_tiruan_sesudah(&pesan, span)?;
            return Ok(Val::unit());
        }
        let iv = self.indeks_bulat(idx, &oty.nama_typeof(), span)?;
        let (eptr, ety) = self.get_index_place(&ptr, &oty, &iv, span)?;
        Ok(self.load_place(&eptr, &ety))
    }

    /// Slot memo `(ptr, panjang bita, jumlah karakter)` fungsi ini, dibuat di blok masuk kalau belum ada.
    pub(crate) fn memo_lokal(&mut self) -> (String, String, String) {
        let ada = |m: &(String, String, String), baris: &[String]| baris.iter().any(|l| l.starts_with(&format!("  {} =", m.0)));
        match self.memo_teks_lokal.clone() {
            Some(m) if ada(&m, &self.entry_allocas) => m,
            _ => {
                let m = (self.alloca_raw("tmlp.", "ptr", None), self.alloca_raw("tmll.", "i64", None), self.alloca_raw("tmln.", "i64", None));
                self.entry_allocas.push(format!("  store ptr null, ptr {}", m.0));
                self.entry_allocas.push(format!("  store i64 -1, ptr {}", m.1));
                self.memo_teks_lokal = Some(m.clone());
                m
            }
        }
    }

    /// Jumlah karakter teks `(sptr, slen)`: memo runtime dibaca langsung di IR, runtime dipanggil cuma kalau
    /// memonya teks lain. Teks ASCII ⇔ jumlah karakter = panjang bita.
    pub(crate) fn jumlah_karakter(&mut self, sptr: &str, slen: &str) -> String {
        // Memo lokal dulu: memo global dibaca ulang tiap karakter di loop `char_at` (`string_ops`), yang lokal jadi
        // register. Alamat yang dipakai ulang sesudah pemulihan arena dibuang `pulihkan_putaran` (AGI-20261119-50).
        let (lp, ll, ln) = self.memo_lokal();
        let (xp, xl, xn) = (self.fresh("tlp."), self.fresh("tll."), self.fresh("tln."));
        self.emit(format!("{} = load ptr, ptr {}", xp, lp));
        self.emit(format!("{} = load i64, ptr {}", xl, ll));
        self.emit(format!("{} = load i64, ptr {}", xn, ln));
        let (d1, d2, dsama) = (self.fresh("tlc."), self.fresh("tlc."), self.fresh("tlc."));
        self.emit(format!("{} = icmp eq ptr {}, {}", d1, xp, sptr));
        self.emit(format!("{} = icmp eq i64 {}, {}", d2, xl, slen));
        self.emit(format!("{} = and i1 {}, {}", dsama, d1, d2));
        let (lkena, lmeleset, lusai) = (self.fresh_label("tl.kena."), self.fresh_label("tl.meleset."), self.fresh_label("tl.usai."));
        self.terminate(format!("br i1 {}, label %{}, label %{}", dsama, lkena, lmeleset));
        self.start_block(lkena.clone());
        self.terminate(format!("br label %{}", lusai));
        self.start_block(lmeleset);
        let n_global = self.jumlah_karakter_global(sptr, slen);
        self.emit(format!("store ptr {}, ptr {}", sptr, lp));
        self.emit(format!("store i64 {}, ptr {}", slen, ll));
        self.emit(format!("store i64 {}, ptr {}", n_global, ln));
        let asal = self.cur_label.clone();
        self.terminate(format!("br label %{}", lusai));
        self.start_block(lusai);
        let n = self.fresh("tljk.");
        self.emit(format!("{} = phi i64 [ {}, %{} ], [ {}, %{} ]", n, xn, lkena, n_global, asal));
        n
    }

    /// `@jrg.hitung_karakter(s, l)`: bita dikurangi bita lanjutan (`10xxxxxx`), delapan sekali lewat `x & ~(x << 1) &
    /// 0x80..80` dijumlah dengan kali `0x0101..01` (tanpa POPCNT); sisa lewat muatan bertumpang; mengisi memo global.
    /// `noinline`: disisipkan, ia menggemukkan loop pemanggil (`mixed_report` +5%).
    fn pastikan_hitung_karakter(&mut self) {
        if !self.declared_externs.insert("jrg.hitung_karakter".to_string()) { return; }
        self.tambah_definisi("define internal i64 @jrg.hitung_karakter(ptr %s, i64 %l) nounwind noinline {\n\
entry:\n  %blok = lshr i64 %l, 3\n  br label %kepala\n\
kepala:\n  %i = phi i64 [0, %entry], [%i1, %badan]\n  %c = phi i64 [0, %entry], [%c1, %badan]\n\
  %ada = icmp ult i64 %i, %blok\n  br i1 %ada, label %badan, label %ekor0\n\
badan:\n  %off = shl i64 %i, 3\n  %p = getelementptr i8, ptr %s, i64 %off\n  %x = load i64, ptr %p, align 1\n\
  %nx = xor i64 %x, -1\n  %ns = shl i64 %nx, 1\n  %a = and i64 %x, %ns\n  %m = and i64 %a, -9187201950435737472\n\
  %m7 = lshr i64 %m, 7\n  %mk = mul i64 %m7, 72340172838076673\n  %pc = lshr i64 %mk, 56\n  %c1 = add i64 %c, %pc\n  %i1 = add i64 %i, 1\n  br label %kepala\n\
ekor0:\n  %r = and i64 %l, 7\n  %tanpa = icmp eq i64 %r, 0\n  br i1 %tanpa, label %bulat, label %ekor1\n\
bulat:\n  br label %selesai\n\
ekor1:\n  %lebar = icmp ne i64 %blok, 0\n  br i1 %lebar, label %tumpang, label %ekorpendek\n\
tumpang:\n  %ot = sub i64 %l, 8\n  %pt = getelementptr i8, ptr %s, i64 %ot\n  %xt = load i64, ptr %pt, align 1\n\
  %nxt = xor i64 %xt, -1\n  %nst = shl i64 %nxt, 1\n  %at = and i64 %xt, %nst\n  %mt = and i64 %at, -9187201950435737472\n\
  %sisa8 = sub i64 8, %r\n  %geser = shl i64 %sisa8, 3\n  %mt2 = lshr i64 %mt, %geser\n\
  %mt7 = lshr i64 %mt2, 7\n  %mtk = mul i64 %mt7, 72340172838076673\n  %pct = lshr i64 %mtk, 56\n  %ct = add i64 %c, %pct\n  br label %selesai\n\
ekorpendek:\n  br label %ekor\n\
ekor:\n  %j = phi i64 [0, %ekorpendek], [%j1, %ekorb]\n  %d = phi i64 [0, %ekorpendek], [%d1, %ekorb]\n\
  %lagi = icmp ult i64 %j, %l\n  br i1 %lagi, label %ekorb, label %selesai\n\
ekorb:\n  %pj = getelementptr i8, ptr %s, i64 %j\n  %b = load i8, ptr %pj\n  %bm = and i8 %b, -64\n\
  %lanjut = icmp eq i8 %bm, -128\n  %lz = zext i1 %lanjut to i64\n  %d1 = add i64 %d, %lz\n  %j1 = add i64 %j, 1\n\
  br label %ekor\n\
selesai:\n  %dl = phi i64 [%c, %bulat], [%ct, %tumpang], [%d, %ekor]\n  %n = sub i64 %l, %dl\n  store ptr %s, ptr @jrg_teks_memo_p\n  store i64 %l, ptr @jrg_teks_memo_l\n\
  store i64 %n, ptr @jrg_teks_memo_n\n  ret i64 %n\n}\n".to_string());
    }

    fn jumlah_karakter_global(&mut self, sptr: &str, slen: &str) -> String {
        self.ensure_extern("@jrg_teks_memo_p = external global ptr\n@jrg_teks_memo_l = external global i64\n\
            @jrg_teks_memo_n = external global i64", "global.teks_memo");
        self.pastikan_hitung_karakter();
        let (mp, ml, mn) = (self.fresh("tmp."), self.fresh("tml."), self.fresh("tmn."));
        self.emit(format!("{} = load ptr, ptr @jrg_teks_memo_p", mp));
        self.emit(format!("{} = load i64, ptr @jrg_teks_memo_l", ml));
        self.emit(format!("{} = load i64, ptr @jrg_teks_memo_n", mn));
        let (c1, c2, sama) = (self.fresh("tmc."), self.fresh("tmc."), self.fresh("tmc."));
        self.emit(format!("{} = icmp eq ptr {}, {}", c1, mp, sptr));
        self.emit(format!("{} = icmp eq i64 {}, {}", c2, ml, slen));
        self.emit(format!("{} = and i1 {}, {}", sama, c1, c2));
        let (kena, meleset, usai) = (self.fresh_label("tm.kena."), self.fresh_label("tm.meleset."), self.fresh_label("tm.usai."));
        self.terminate(format!("br i1 {}, label %{}, label %{}", sama, kena, meleset));
        self.start_block(kena.clone());
        self.terminate(format!("br label %{}", usai));
        self.start_block(meleset.clone());
        let n1 = self.fresh("tmh.");
        self.emit(format!("{} = call i64 @jrg.hitung_karakter(ptr {}, i64 {})", n1, sptr, slen));
        self.terminate(format!("br label %{}", usai));
        self.start_block(usai);
        let n = self.fresh("tmjk.");
        self.emit(format!("{} = phi i64 [ {}, %{} ], [ {}, %{} ]", n, mn, kena, n1, meleset));
        n
    }

    /// `str::char_at(s, i)` dengan kalimat gagal milik lapis (`str_char_at`), lalu jalur `s[i]`.
    pub(crate) fn char_at_langsung(&mut self, sv: &Val, iv: &Val) -> Result<Val, String> {
        let (sptr, slen) = self.split_str(sv);
        let n = self.jumlah_karakter(&sptr, &slen);
        let (neg, tambah, ix) = (self.fresh("cang."), self.fresh("caplus."), self.fresh("caix."));
        self.emit(format!("{} = icmp slt i64 {}, 0", neg, iv.text));
        self.emit(format!("{} = add i64 {}, {}", tambah, iv.text, n));
        self.emit(format!("{} = select i1 {}, i64 {}, i64 {}", ix, neg, tambah, iv.text));
        let (c1, c2, luar) = (self.fresh("calo."), self.fresh("cahi."), self.fresh("caluar."));
        self.emit(format!("{} = icmp slt i64 {}, 0", c1, ix));
        self.emit(format!("{} = icmp sge i64 {}, {}", c2, ix, n));
        self.emit(format!("{} = or i1 {}, {}", luar, c1, c2));
        let (gagal, lanjut) = (self.fresh_label("ca.gagal."), self.fresh_label("ca.lanjut."));
        self.terminate(format!("br i1 {}, label %{}, label %{}, !prof !0", luar, gagal, lanjut));
        self.start_block(gagal);
        self.ensure_extern("declare void @jrg_panik_pola(ptr, i64, i64, i64) cold nounwind noreturn", "jrg_panik_pola");
        let pola = self.intern_string("str::char_at: index \u{1} di luar batas (panjang \u{2})");
        let (pp, pl) = self.split_str(&pola);
        self.emit(format!("call void @jrg_panik_pola(ptr {}, i64 {}, i64 {}, i64 {})", pp, pl, iv.text, n));
        self.terminate("unreachable".to_string());
        self.start_block(lanjut);
        self.karakter_string(sv, &Val { text: ix, ty: JrgType::lebar_mesin() })
    }

    /// Kursor UTF-8 fungsi ini (rinciannya di `pastikan_teks_karakter`): karakter berikutnya dibaca dari posisi terakhir,
    /// bukan dari awal. Dibuang `pulihkan_putaran` bersama memo jumlah karakter (alamat dipakai ulang).
    pub(crate) fn kursor_teks(&mut self) -> String {
        let ada = |k: &String, baris: &[String]| baris.iter().any(|l| l.starts_with(&format!("  {} =", k)));
        match self.kursor_teks_lokal.clone() {
            Some(k) if ada(&k, &self.entry_allocas) => k,
            _ => {
                let k = self.alloca_raw("tkur.", "{ ptr, i64, i64, i64, i64 }", None);
                self.entry_allocas.push(format!("  store ptr null, ptr {}", k));
                self.kursor_teks_lokal = Some(k.clone());
                k
            }
        }
    }

    /// `@jrg.teks_karakter(s, l, i, kursor)`: karakter ke-`i` (sudah diperiksa batasnya) teks UTF-8 sah, mulai dari kursor
    /// kalau teksnya sama dan `i` tidak mundur; padanan `jrg_str_char_at` tanpa panggilan runtime.
    fn pastikan_teks_karakter(&mut self) {
        if !self.declared_externs.insert("jrg.teks_karakter".to_string()) { return; }
        // Kursor: { teks, panjang, indeks karakter BERIKUTNYA, offset bitanya, offset karakter terakhir yang dibaca }.
        self.tambah_definisi("define internal i32 @jrg.teks_karakter(ptr %s, i64 %l, i64 %ix, ptr %k) nounwind alwaysinline {\n\
entry:\n  %kp = load ptr, ptr %k\n  %klg = getelementptr {TK}, ptr %k, i64 0, i32 1\n  %kl = load i64, ptr %klg\n\
  %kng = getelementptr {TK}, ptr %k, i64 0, i32 2\n  %kn = load i64, ptr %kng\n\
  %kbg = getelementptr {TK}, ptr %k, i64 0, i32 3\n  %kb = load i64, ptr %kbg\n\
  %kcg = getelementptr {TK}, ptr %k, i64 0, i32 4\n  %kc = load i64, ptr %kcg\n\
  %s1 = icmp eq ptr %kp, %s\n  %s2 = icmp eq i64 %kl, %l\n  %sama = and i1 %s1, %s2\n\
  %s3 = icmp sle i64 %kn, %ix\n  %maju = and i1 %sama, %s3\n  %kn1 = sub i64 %kn, 1\n  %s4 = icmp eq i64 %kn1, %ix\n\
  %ulang = and i1 %sama, %s4\n  %ia = select i1 %maju, i64 %kn, i64 0\n  %ba = select i1 %maju, i64 %kb, i64 0\n\
  %i0 = select i1 %ulang, i64 %ix, i64 %ia\n  %b0 = select i1 %ulang, i64 %kc, i64 %ba\n  br label %cek\n\
cek:\n  %i = phi i64 [%i0, %entry], [%i1, %langkah]\n  %b = phi i64 [%b0, %entry], [%b1, %langkah]\n\
  %pg = getelementptr i8, ptr %s, i64 %b\n  %c0 = load i8, ptr %pg\n  %z = zext i8 %c0 to i64\n\
  %g1 = icmp uge i64 %z, 192\n  %g2 = icmp uge i64 %z, 224\n  %g3 = icmp uge i64 %z, 240\n\
  %e1 = zext i1 %g1 to i64\n  %e2 = zext i1 %g2 to i64\n  %e3 = zext i1 %g3 to i64\n\
  %n1 = add i64 %e1, %e2\n  %n2 = add i64 %n1, %e3\n  %n = add i64 %n2, 1\n\
  %sampai = icmp eq i64 %i, %ix\n  br i1 %sampai, label %dekode, label %langkah\n\
langkah:\n  %b1 = add i64 %b, %n\n  %i1 = add i64 %i, 1\n  br label %cek\n\
dekode:\n  store ptr %s, ptr %k\n  store i64 %l, ptr %klg\n  %ixn = add i64 %ix, 1\n  store i64 %ixn, ptr %kng\n\
  %bn = add i64 %b, %n\n  store i64 %bn, ptr %kbg\n  store i64 %b, ptr %kcg\n\
  %p1 = getelementptr i8, ptr %pg, i64 1\n  %p2 = getelementptr i8, ptr %pg, i64 2\n  %p3 = getelementptr i8, ptr %pg, i64 3\n\
  switch i64 %n, label %satu [ i64 2, label %dua i64 3, label %tiga i64 4, label %empat ]\n\
satu:\n  %r1 = trunc i64 %z to i32\n  ret i32 %r1\n\
dua:\n  %d1 = load i8, ptr %p1\n  %d1z = zext i8 %d1 to i32\n  %d1m = and i32 %d1z, 63\n  %z2 = trunc i64 %z to i32\n\
  %z2m = and i32 %z2, 31\n  %z2s = shl i32 %z2m, 6\n  %r2 = or i32 %z2s, %d1m\n  ret i32 %r2\n\
tiga:\n  %t1 = load i8, ptr %p1\n  %t1z = zext i8 %t1 to i32\n  %t1m = and i32 %t1z, 63\n  %t1s = shl i32 %t1m, 6\n\
  %t2 = load i8, ptr %p2\n  %t2z = zext i8 %t2 to i32\n  %t2m = and i32 %t2z, 63\n  %z3 = trunc i64 %z to i32\n\
  %z3m = and i32 %z3, 15\n  %z3s = shl i32 %z3m, 12\n  %r3a = or i32 %z3s, %t1s\n  %r3 = or i32 %r3a, %t2m\n  ret i32 %r3\n\
empat:\n  %f1 = load i8, ptr %p1\n  %f1z = zext i8 %f1 to i32\n  %f1m = and i32 %f1z, 63\n  %f1s = shl i32 %f1m, 12\n\
  %f2 = load i8, ptr %p2\n  %f2z = zext i8 %f2 to i32\n  %f2m = and i32 %f2z, 63\n  %f2s = shl i32 %f2m, 6\n\
  %f3 = load i8, ptr %p3\n  %f3z = zext i8 %f3 to i32\n  %f3m = and i32 %f3z, 63\n  %z4 = trunc i64 %z to i32\n\
  %z4m = and i32 %z4, 7\n  %z4s = shl i32 %z4m, 18\n  %r4a = or i32 %z4s, %f1s\n  %r4b = or i32 %r4a, %f2s\n\
  %r4 = or i32 %r4b, %f3m\n  ret i32 %r4\n}\n".replace("{TK}", "{ ptr, i64, i64, i64, i64 }"));
    }

    /// `s[i]` — karakter ke-`i` sebuah string, sebagai `rune`.
    pub(crate) fn karakter_string(&mut self, sv: &Val, iv: &Val) -> Result<Val, String> {
        let (sptr, slen) = self.split_str(sv);
        // Panjang dalam KARAKTER, bukan byte — itu satuan yang dipakai
        // indeksnya, jadi pemeriksaan batas harus memakai satuan yang sama.
        let n = self.jumlah_karakter(&sptr, &slen);
        let ix = self.emit_bounds_check_dyn(iv, &n, ("string", "karakter"));

        // ASCII: karakternya bita ke-`i`, dibaca langsung; selain itu lewat runtime.
        let ascii = self.fresh("sasc.");
        self.emit(format!("{} = icmp eq i64 {}, {}", ascii, n, slen));
        let (baca, panggil, usai) = (self.fresh_label("schr.baca."), self.fresh_label("schr.panggil."), self.fresh_label("schr.usai."));
        self.terminate(format!("br i1 {}, label %{}, label %{}", ascii, baca, panggil));
        self.start_block(baca.clone());
        let (g, b, c1) = (self.fresh("schg."), self.fresh("schb."), self.fresh("schz."));
        self.emit(format!("{} = getelementptr i8, ptr {}, i64 {}", g, sptr, ix.text));
        self.emit(format!("{} = load i8, ptr {}", b, g));
        self.emit(format!("{} = zext i8 {} to i32", c1, b));
        self.terminate(format!("br label %{}", usai));
        self.start_block(panggil.clone());
        let c2 = self.fresh("schr.");
        let kursor = self.kursor_teks();
        self.pastikan_teks_karakter();
        self.emit(format!(
            "{} = call i32 @jrg.teks_karakter(ptr {}, i64 {}, i64 {}, ptr {})",
            c2, sptr, slen, ix.text, kursor
        ));
        self.terminate(format!("br label %{}", usai));
        self.start_block(usai);
        let c = self.fresh("schp.");
        self.emit(format!("{} = phi i32 [ {}, %{} ], [ {}, %{} ]", c, c1, baca, c2, panggil));
        Ok(Val { text: c, ty: JrgType::Rune })
    }

    pub fn codegen_slice(&mut self, obj: &Expr, lo: &Option<Box<Expr>>, hi: &Option<Box<Expr>>, span: Span) -> Result<Val, String> {
        let (ptr, oty) = self.get_place(obj)?;
        // Kedua batas dievaluasi dulu, baru wadah dan jenisnya diperiksa — urutan acuan.
        let batas = |cg: &mut Self, e: &Option<Box<Expr>>| -> Result<Option<Val>, String> {
            e.as_ref().map(|e| cg.codegen_expr(e, Some(&JrgType::int_bawaan()))).transpose()
        };
        let lo_e = batas(self, lo)?;
        let hi_e = batas(self, hi)?;
        if oty == JrgType::Any {
            let v = self.load_place(&ptr, &oty);
            return self.potong_bertag(&v, lo_e, hi_e, span);
        }
        if let JrgType::Tuple(_) = &oty {
            return self.potong_tuple(&ptr, &oty, (lo, lo_e), (hi, hi_e), span);
        }
        let (elem_ty, base_ptr, base_len) = match &oty {
            JrgType::Array(elem, n) => {
                let bp = self.fresh("slb.");
                self.emit(format!("{} = getelementptr {}, ptr {}, i64 0, i64 0", bp, oty.llvm_ty(), ptr));
                ((**elem).clone(), bp, Val { text: n.to_string(), ty: JrgType::lebar_mesin() })
            }
            JrgType::Slice(elem) => {
                let pfield = self.fresh("slsp.");
                self.emit(format!("{} = getelementptr %JrgSlice, ptr {}, i32 0, i32 0", pfield, ptr));
                let dataptr = self.fresh("slsd.");
                self.emit(format!("{} = load ptr, ptr {}", dataptr, pfield));
                let lfield = self.fresh("slsl.");
                self.emit(format!("{} = getelementptr %JrgSlice, ptr {}, i32 0, i32 1", lfield, ptr));
                let lenv = self.fresh("slslv.");
                self.emit(format!("{} = load i64, ptr {}", lenv, lfield));
                ((**elem).clone(), dataptr, Val { text: lenv, ty: JrgType::lebar_mesin() })
            }
            // String: potongan per KARAKTER, hasilnya string — bukan slice
            // atas byte. Ditangani terpisah karena satuannya beda dari
            // semua tipe lain di sini.
            JrgType::Str => {
                let sv = self.load_place(&ptr, &oty);
                return self.potong_string_val(&sv, lo_e, hi_e, span);
            }
            _ => {
                let pesan = crate::interpreter::galat_index::bukan_bisa_dipotong(&self.nama_acuan(&oty));
                self.tempat_tiruan_sesudah(&pesan, span)?;
                return Ok(Val::unit());
            }
        };
        let Some((lo_v, hi_v)) = self.batas_potongan_dicek(lo_e, hi_e, &base_len, span)? else {
            return Ok(Val::unit());
        };
        let newlen = self.fresh("sll.");
        self.emit(format!("{} = sub i64 {}, {}", newlen, hi_v.text, lo_v.text));

        // ── slice MEMILIKI buffernya sendiri ─────────────────────────────
        let ukuran_elem = self.types.sizeof(&elem_ty);
        let align_elem = self.types.alignof(&elem_ty);
        self.ensure_extern("declare ptr @jrg_alloc(i64, i64)", "jrg_alloc");
        self.ensure_extern(
            "declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)",
            "llvm.memcpy.p0.p0.i64");

        let byte = self.fresh("slby.");
        self.emit(format!("{} = mul i64 {}, {}", byte, newlen, ukuran_elem));
        let newptr = self.fresh("slp.");
        self.emit(format!("{} = call ptr @jrg_alloc(i64 {}, i64 {})",
                          newptr, byte, align_elem));
        let asal = self.fresh("slsrc.");
        self.emit(format!("{} = getelementptr {}, ptr {}, i64 {}",
                          asal, elem_ty.llvm_ty(), base_ptr, lo_v.text));
        self.emit(format!(
            "call void @llvm.memcpy.p0.p0.i64(ptr {}, ptr {}, i64 {}, i1 false)",
            newptr, asal, byte));
        let s1 = self.fresh("slv.");
        self.emit(format!("{} = insertvalue %JrgSlice undef, ptr {}, 0", s1, newptr));
        let s2 = self.fresh("slv.");
        self.emit(format!("{} = insertvalue %JrgSlice {}, i64 {}, 1", s2, s1, newlen));
        Ok(Val { text: s2, ty: JrgType::Slice(Box::new(elem_ty)) })
    }

    /// Potongan atas nilai bertag, dipilih dari tagnya saat jalan — dulu ditolak saat kompilasi.
    /// Teks dipotong per karakter; isi yang tak bisa dipotong gagal dengan kalimat acuan.
    fn potong_bertag(&mut self, v: &Val, lo: Option<Val>, hi: Option<Val>, span: Span) -> Result<Val, String> {
        use super::codegen_any::{TAG_BURAM, TAG_SLICE, TAG_STR};
        let lama = self.span_kini.replace(span);
        let hasil = self.alloca_typed("ptgt.", &JrgType::Any);
        let tag = self.tag_any(v);
        let (lt, lb, lk, lz) = (self.fresh_label("ptgt.teks."), self.fresh_label("ptgt.lain."),
                                self.fresh_label("ptgt.koleksi."), self.fresh_label("ptgt.akhir."));
        let teks = self.fresh("ptgt.");
        self.emit(format!("{} = icmp eq i32 {}, {}", teks, tag.text, TAG_STR));
        self.terminate(format!("br i1 {}, label %{}, label %{}", teks, lt, lb));
        self.start_block(lt);
        let s = self.buka_any(v, &JrgType::Str, span)?;
        let (lo2, hi2) = (lo.clone(), hi.clone());
        let r = self.potong_string_val(&s, lo, hi, span)?;
        let k = self.kotak_any(&r, span)?;
        self.emit(format!("store %JrgAny {}, ptr {}", k.text, hasil));
        self.terminate(format!("br label %{}", lz));
        self.start_block(lb);
        // Array bertag dipotong lewat lukisan isinya (`jrg_potong_bertag`); tuple bertag belum.
        let (a, b, c) = (self.fresh("ptgt."), self.fresh("ptgt."), self.fresh("ptgt."));
        self.emit(format!("{} = icmp eq i32 {}, {}", a, tag.text, TAG_SLICE));
        self.emit(format!("{} = icmp eq i32 {}, {}", b, tag.text, TAG_BURAM));
        self.emit(format!("{} = or i1 {}, {}", c, a, b));
        let (lg, ll, lt2) = (self.fresh_label("ptgt.gagal."), lk, self.fresh_label("ptgt.tupel."));
        self.terminate(format!("br i1 {}, label %{}, label %{}", c, ll, lg));
        self.start_block(ll);
        let larik = self.fresh_label("ptgt.larik.");
        self.terminate(format!("br i1 {}, label %{}, label %{}", a, larik, lt2));
        self.start_block(larik);
        let panjang = self.fresh("ptgt.");
        self.emit(format!("{} = extractvalue %JrgAny {}, 1, 1", panjang, v.text));
        let panjang = Val { text: panjang, ty: JrgType::lebar_mesin() };
        if let Some((lo_v, hi_v)) = self.batas_potongan_dicek(lo2, hi2, &panjang, span)? {
            let (asal, rc, ok) = (self.spill_to_place(v), self.fresh("ptgt."), self.fresh("ptgt."));
            self.ensure_extern("declare i32 @jrg_potong_bertag(ptr, ptr, i64, i64)", "jrg_potong_bertag");
            self.emit(format!("{} = call i32 @jrg_potong_bertag(ptr {}, ptr {}, i64 {}, i64 {})",
                              rc, hasil, asal, lo_v.text, hi_v.text));
            self.emit(format!("{} = icmp eq i32 {}, 0", ok, rc));
            let vv = v.clone();
            self.gagal_bila(&ok, |cg| cg.panik_tipe_any(&vv, |t| format!(
                "potongan atas `{}` di dalam nilai bertag belum didukung backend LLVM — beri anotasi tipe \
                 di tempat nilainya diikat (`let a: []int = ..`)", t)));
        }
        self.terminate(format!("br label %{}", lz));
        self.start_block(lt2);
        self.panik_tipe_any(v, |t| format!(
            "potongan atas `{}` di dalam nilai bertag belum didukung backend LLVM — beri anotasi tipe \
             di tempat nilainya diikat (`let a: []int = ..`)", t));
        self.start_block(lg);
        self.panik_tipe_any(v, |t| crate::interpreter::galat_index::bukan_bisa_dipotong(t));
        self.start_block(lz);
        self.span_kini = lama;
        Ok(self.load_place(&hasil, &JrgType::Any))
    }

    /// Batas potongan yang sudah dievaluasi, diperiksa urut acuan: jenis awal, jangkauan awal,
    /// jenis akhir, lalu sisanya. `None` = sudah gagal saat jalan (blok sesudahnya mati).
    fn batas_potongan_dicek(&mut self, lo: Option<Val>, hi: Option<Val>, panjang: &Val, span: Span)
        -> Result<Option<(Val, Val)>, String>
    {
        let salah = |v: &Option<Val>| v.as_ref().is_some_and(|v| !v.ty.is_int() && !matches!(v.ty, JrgType::Never | JrgType::Any));
        let nol = Val { text: "0".into(), ty: JrgType::lebar_mesin() };
        if salah(&lo) || salah(&hi) {
            let sisi = if salah(&lo) { "awal" } else { "akhir" };
            if sisi == "akhir" {
                if let Some(l) = &lo {
                    let l = self.jenuh_i64(l);
                    self.emit_slice_bounds_check(&l, panjang, &panjang.text);
                }
            }
            let v = if sisi == "awal" { lo.unwrap() } else { hi.unwrap() };
            let pesan = crate::interpreter::galat_index::batas_potongan_tipe(sisi, &v.ty.nama_typeof());
            self.tempat_tiruan_sesudah(&pesan, span)?;
            return Ok(None);
        }
        let lo_v = lo.map(|v| self.jenuh_i64(&v)).unwrap_or(nol);
        let hi_v = hi.map(|v| self.jenuh_i64(&v)).unwrap_or_else(|| panjang.clone());
        Ok(Some(self.emit_slice_bounds_check(&lo_v, &hi_v, &panjang.text)))
    }

    /// `t[a:b]`: tipe hasilnya bergantung pada batasnya, jadi batasnya harus pasti saat kompilasi.
    fn potong_tuple(&mut self, ptr: &str, oty: &JrgType, lo: (&Option<Box<Expr>>, Option<Val>),
                    hi: (&Option<Box<Expr>>, Option<Val>), span: Span) -> Result<Val, String> {
        use crate::interpreter::galat_index as g;
        let JrgType::Tuple(elems) = oty else { unreachable!() };
        let n = elems.len();
        for (sisi, v) in [("awal", &lo.1), ("akhir", &hi.1)] {
            if let Some(v) = v {
                if !v.ty.is_int() && !matches!(v.ty, JrgType::Never | JrgType::Any) {
                    self.tempat_tiruan_sesudah(&g::batas_potongan_tipe(sisi, &v.ty.nama_typeof()), span)?;
                    return Ok(Val::unit());
                }
            }
        }
        let konstan = |e: &Option<Box<Expr>>| -> Result<Option<i64>, String> {
            match e {
                None => Ok(None),
                Some(e) => Self::indeks_konstan(e).map(Some).ok_or_else(|| super::galat::tandai(span,
                    "batas potongan tuple di backend LLVM harus angka yang sudah pasti saat kompilasi (`t[1:]`) — \
                     elemen tuple boleh bertipe berbeda, jadi tipe hasil `t[a:b]` bergantung pada batasnya")),
            }
        };
        // Batas dari variabel: tiap pasangan sah dipilih saat jalan, hasilnya nilai bertag (seperti `t[i]`).
        if (konstan(lo.0).is_err() || konstan(hi.0).is_err()) && n <= 16 {
            return self.potong_tuple_dinamis(ptr, oty, lo.1, hi.1, span);
        }
        let (lo_k, hi_k) = (konstan(lo.0)?, konstan(hi.0)?);
        let mut pos = [0usize, n];
        for (j, (sisi, k)) in [("awal", lo_k), ("akhir", hi_k)].into_iter().enumerate() {
            let Some(raw) = k else { continue };
            let p = if raw < 0 { raw + n as i64 } else { raw };
            if p < 0 || p > n as i64 {
                self.tempat_tiruan_sesudah(&g::batas_potongan_luar(sisi, raw as i128, n), span)?;
                return Ok(Val::unit());
            }
            pos[j] = p as usize;
        }
        if pos[0] > pos[1] {
            self.tempat_tiruan_sesudah(&g::potongan_terbalik(pos[0], pos[1]), span)?;
            return Ok(Val::unit());
        }
        // Tuple tanpa elemen: `{ }`, tampil `()`, `typeof` `tuple` — seperti acuan (dulu ditolak), lewat `sub_tuple`.
        let asal = self.load_place(ptr, oty);
        Ok(self.sub_tuple(&asal, oty, pos[0], pos[1]))
    }

    /// Elemen `a..b` tuple `asal` (bertipe `oty`) sebagai tuple baru.
    fn sub_tuple(&mut self, asal: &Val, oty: &JrgType, a: usize, b: usize) -> Val {
        let JrgType::Tuple(elems) = oty else { unreachable!() };
        if a == b { return Val { text: "zeroinitializer".into(), ty: JrgType::Tuple(Vec::new()) }; }
        let hasil_ty = JrgType::Tuple(elems[a..b].to_vec());
        let mut agg = "undef".to_string();
        for (j, i) in (a..b).enumerate() {
            let e = self.fresh("tpot.");
            self.emit(format!("{} = extractvalue {} {}, {}", e, oty.llvm_ty(), asal.text, i));
            let r = self.fresh("tpot.");
            self.emit(format!("{} = insertvalue {} {}, {} {}, {}", r, hasil_ty.llvm_ty(), agg, elems[i].llvm_ty(), e, j));
            agg = r;
        }
        Val { text: agg, ty: hasil_ty }
    }

    /// `t[a:b]` dengan batas dari variabel: batasnya diperiksa dengan kalimat acuan, lalu pasangan
    /// `(a, b)` dipilih lewat satu `switch` atas `a * (n + 1) + b`; tiap lengan mengotakkan potongannya.
    fn potong_tuple_dinamis(&mut self, ptr: &str, oty: &JrgType, lo: Option<Val>, hi: Option<Val>, span: Span) -> Result<Val, String> {
        let JrgType::Tuple(elems) = oty else { unreachable!() };
        let n = elems.len();
        let panjang = Val { text: n.to_string(), ty: JrgType::lebar_mesin() };
        let Some((a, b)) = self.batas_potongan_dicek(lo, hi, &panjang, span)? else { return Ok(Val::unit()) };
        let asal = self.load_place(ptr, oty);
        let kunci = self.fresh("tpd.");
        self.emit(format!("{} = mul i64 {}, {}", kunci, a.text, n + 1));
        let kunci2 = self.fresh("tpd.");
        self.emit(format!("{} = add i64 {}, {}", kunci2, kunci, b.text));
        let hasil = self.alloca_typed("tpd.", &JrgType::Any);
        let usai = self.fresh_label("tpd.usai.");
        let mut lengan = Vec::new();
        for x in 0..=n { for y in x..=n { lengan.push((x, y, self.fresh_label("tpd.l."))); } }
        let kasus: Vec<String> = lengan.iter().map(|(x, y, l)| format!("i64 {}, label %{}", x * (n + 1) + y, l)).collect();
        self.terminate(format!("switch i64 {}, label %{} [ {} ]", kunci2, usai, kasus.join(" ")));
        for (x, y, l) in lengan {
            self.start_block(l);
            let v = self.sub_tuple(&asal, oty, x, y);
            let k = self.kotak_any(&v, span)?;
            self.emit(format!("store %JrgAny {}, ptr {}", k.text, hasil));
            self.terminate(format!("br label %{}", usai));
        }
        self.start_block(usai);
        Ok(self.load_place(&hasil, &JrgType::Any))
    }

    /// `s[lo:hi]` — potongan string, per KARAKTER.
    pub(crate) fn potong_string(&mut self, sv: &Val, lo: &Option<Box<Expr>>, hi: &Option<Box<Expr>>) -> Result<Val, String> {
        self.ensure_extern("declare i64 @jrg_str_char_count(ptr, i64)", "jrg_str_char_count");
        self.ensure_extern("declare void @jrg_str_slice(ptr, i64, i64, i64, ptr, ptr)", "jrg_str_slice");

        let (sptr, slen) = self.split_str(sv);
        let n = self.fresh("sscnt.");
        self.emit(format!("{} = call i64 @jrg_str_char_count(ptr {}, i64 {})", n, sptr, slen));

        let lo_v = match lo {
            Some(e) => { let v = self.codegen_expr(e, Some(&JrgType::int_bawaan()))?; self.jenuh_i64(&v) }
            None => Val { text: "0".into(), ty: JrgType::lebar_mesin() },
        };
        let hi_v = match hi {
            Some(e) => { let v = self.codegen_expr(e, Some(&JrgType::int_bawaan()))?; self.jenuh_i64(&v) }
            None => Val { text: n.clone(), ty: JrgType::lebar_mesin() },
        };
        let (lo_v, hi_v) = self.emit_slice_bounds_check(&lo_v, &hi_v, &n);
        self.potong_string_sah(&sptr, &slen, &lo_v, &hi_v)
    }

    /// `s[lo:hi]` yang batasnya sudah dievaluasi: jenisnya diperiksa dengan kalimat acuan.
    fn potong_string_val(&mut self, sv: &Val, lo: Option<Val>, hi: Option<Val>, span: Span) -> Result<Val, String> {
        self.ensure_extern("declare i64 @jrg_str_char_count(ptr, i64)", "jrg_str_char_count");
        self.ensure_extern("declare void @jrg_str_slice(ptr, i64, i64, i64, ptr, ptr)", "jrg_str_slice");
        let (sptr, slen) = self.split_str(sv);
        let n = self.fresh("sscnt.");
        self.emit(format!("{} = call i64 @jrg_str_char_count(ptr {}, i64 {})", n, sptr, slen));
        let panjang = Val { text: n, ty: JrgType::lebar_mesin() };
        let Some((lo_v, hi_v)) = self.batas_potongan_dicek(lo, hi, &panjang, span)? else {
            return Ok(Val::unit());
        };
        self.potong_string_sah(&sptr, &slen, &lo_v, &hi_v)
    }

    fn potong_string_sah(&mut self, sptr: &str, slen: &str, lo_v: &Val, hi_v: &Val) -> Result<Val, String> {
        let outp = self.alloca_raw("ssp.", "ptr", None);
        let outl = self.alloca_raw("ssl.", "i64", None);
        self.emit(format!(
            "call void @jrg_str_slice(ptr {}, i64 {}, i64 {}, i64 {}, ptr {}, ptr {})",
            sptr, slen, lo_v.text, hi_v.text, outp, outl));
        self.join_str(&outp, &outl)
    }

}


pub fn is_bare_array_type(te: &TypeExpr) -> bool {
    matches!(te, TypeExpr::Named(NamedType { name, args, .. }) if name == "array" && args.is_empty())
}

/// Dict di dalam dict yang isinya menuju nilai bertag (`dict<dict<int>>` ke `dict<dict<bertag>>`).
/// Kebalikan `isi_jadi_bertag` di dalam slice: `array<array<nilai bertag>>` ke `array<array<string>>`.
fn isi_dibuka(a: &JrgType, b: &JrgType) -> bool {
    match (a, b) {
        (JrgType::Slice(x), JrgType::Slice(y)) => **x == JrgType::Any && **y != JrgType::Any
            && !matches!(**y, JrgType::Slice(_) | JrgType::Array(..) | JrgType::Dict(_))
            && super::codegen_any::tag_untuk(y).is_some() || isi_dibuka(x, y),
        _ => false,
    }
}

fn isi_jadi_bertag(a: &JrgType, b: &JrgType) -> bool {
    match (a, b) {
        (JrgType::Dict(x), JrgType::Dict(y))
        // Slice juga: `array<array<string>>` ke `array<array<nilai bertag>>` (`std/diff`).
        | (JrgType::Slice(x) | JrgType::Array(x, _), JrgType::Slice(y)) => **x != JrgType::Any && **y == JrgType::Any
            && super::codegen_any::tag_untuk(x).is_some() || isi_jadi_bertag(x, y),
        _ => false,
    }
}
