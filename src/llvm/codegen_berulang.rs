// src/llvm/codegen_berulang.rs — tipe yang memuat dirinya lewat slice atau dict (`struct N { anak: []N }`).
// Tampil, `==` dan salin-dalamnya jadi satu fungsi per tipe yang memanggil dirinya saat jalan;
// penurunan sebaris atas tipe seperti itu tidak berujung dan menghabiskan stack `jrgc` sendiri.

use crate::lexer::Span;

use super::codegen::{BantuTipe, Codegen, KerjaFn, Val};
use super::types::JrgType;

impl Codegen {
    /// `Some(nama)` kalau `ty` struct/enum berulang yang harus lewat fungsi bantunya di sini.
    /// Di badan fungsi bantu itu sendiri tingkat pertamanya diturunkan sebaris, sekali.
    pub(crate) fn lewat_bantu(&mut self, ty: &JrgType) -> bool {
        let (JrgType::Struct(n) | JrgType::Enum(n)) = ty else { return false };
        if self.sebaris_sekali.as_deref() == Some(n.as_str()) {
            self.sebaris_sekali = None;
            return false;
        }
        self.types.berulang(n)
    }

    fn nama_bantu(jenis: BantuTipe, ty: &JrgType) -> String {
        let awal = match jenis { BantuTipe::Tampil => "tampil", BantuTipe::Sama => "sama", BantuTipe::Salin => "salin" };
        format!("{}.tipe.{}", awal, ty.mangle_frag())
    }

    fn simbol_bantu(&mut self, jenis: BantuTipe, ty: &JrgType) -> String {
        let nama = Self::nama_bantu(jenis, ty);
        if self.bantu_tipe_ada.insert(nama.clone()) {
            self.antre_fn(KerjaFn::BantuTipe { jenis, ty: ty.clone() });
        }
        super::mangle::llvm_quoted_ident(&nama)
    }

    /// Tampilan `v` lewat `@tampil.tipe.T(ptr)`. Di badan fungsi bantu tampil, anak bertipe berulang TIDAK ditampilkan
    /// di tempat: nilainya disalin ke heap dan dicatat (`jrg_tampil_tunda`, penanda di teksnya); di luar badan itu
    /// `jrg_tampil_rangkai` merangkai semuanya — linear, tanpa rekursi (#1396).
    pub(crate) fn tampil_lewat_bantu(&mut self, v: &Val) -> Val {
        let f = self.simbol_bantu(BantuTipe::Tampil, &v.ty);
        let r = self.fresh("tbt.");
        if self.tampil_di_bantu {
            self.ensure_extern("declare ptr @jrg_alloc(i64, i64)", "jrg_alloc");
            self.ensure_extern("declare %JrgStr @jrg_tampil_tunda(ptr, ptr)", "jrg_tampil_tunda");
            let (n, a) = (self.types.sizeof(&v.ty).max(1), self.types.alignof(&v.ty).max(1));
            let h = self.fresh("tbh.");
            self.emit(format!("{} = call ptr @jrg_alloc(i64 {}, i64 {})", h, n, a));
            self.emit(format!("store {} {}, ptr {}", v.ty.llvm_ty(), v.text, h));
            self.emit(format!("{} = call %JrgStr @jrg_tampil_tunda(ptr @{}, ptr {})", r, f, h));
            return Val { text: r, ty: JrgType::Str };
        }
        let p = self.spill_to_place(v);
        self.emit(format!("{} = call %JrgStr @{}(ptr {})", r, f, p));
        self.ensure_extern("declare %JrgStr @jrg_tampil_rangkai(%JrgStr)", "jrg_tampil_rangkai");
        let g = self.fresh("tbg.");
        self.emit(format!("{} = call %JrgStr @jrg_tampil_rangkai(%JrgStr {})", g, r));
        Val { text: g, ty: JrgType::Str }
    }

    /// `l == r` lewat `@sama.tipe.T(ptr, ptr) -> i8`, di-AND-kan ke `slot`.
    pub(crate) fn sama_lewat_bantu(&mut self, slot: &str, ty: &JrgType, l: &str, r: &str) {
        let f = self.simbol_bantu(BantuTipe::Sama, ty);
        let lp = self.spill_to_place(&Val { text: l.to_string(), ty: ty.clone() });
        let rp = self.spill_to_place(&Val { text: r.to_string(), ty: ty.clone() });
        let h = self.fresh("sbt.");
        self.emit(format!("{} = call i8 @{}(ptr {}, ptr {})", h, f, lp, rp));
        self.dan_ke_slot(slot, &Val { text: h, ty: JrgType::Bool });
    }

    /// Salin-dalam `v` lewat `@salin.tipe.T(ptr)`, di tempat. Di luar badan penyalin, kotak yang ditunda di dalamnya
    /// dikuras di sini (`jrg_salin_kuras`): rantai sejuta simpul tidak memakan stack C (#1389).
    pub(crate) fn salin_lewat_bantu(&mut self, v: &Val) -> Val {
        let f = self.simbol_bantu(BantuTipe::Salin, &v.ty);
        let p = self.spill_to_place(v);
        self.emit(format!("call void @{}(ptr {})", f, p));
        if !self.salin_di_bantu {
            self.ensure_extern("declare void @jrg_salin_kuras()", "jrg_salin_kuras");
            self.emit("call void @jrg_salin_kuras()".to_string());
        }
        self.load_place(&p, &v.ty)
    }

    /// Salin-dalam field di `fp` (bertipe `t`, apa adanya di tempat) dan tulis balik. Di badan penyalin, `Kotak`
    /// berisi tipe berulang mendapat kotak baru berisi salinan DANGKAL, dan salinan dalamnya ditunda — di tempat, ke
    /// kotak baru itu, jadi kerjanya sudah di tujuan akhir.
    pub(crate) fn salin_field_di_tempat(&mut self, fp: &str, t: &JrgType) {
        if let JrgType::Kotak(isi) = t {
            if self.salin_di_bantu && matches!(&**isi, JrgType::Struct(n) | JrgType::Enum(n) if self.types.berulang(n)) {
                let isi = (**isi).clone();
                let (lama, baru, nilai) = (self.fresh("skl."), self.fresh("skb."), self.fresh("skv."));
                self.emit(format!("{} = load ptr, ptr {}", lama, fp));
                self.ensure_extern("declare ptr @jrg_alloc(i64, i64)", "jrg_alloc");
                let (n, a) = (self.types.sizeof(&isi).max(1), self.types.alignof(&isi).max(1));
                self.emit(format!("{} = call ptr @jrg_alloc(i64 {}, i64 {})", baru, n, a));
                self.emit(format!("{} = load {}, ptr {}", nilai, isi.llvm_ty(), lama));
                self.emit(format!("store {} {}, ptr {}", isi.llvm_ty(), nilai, baru));
                self.emit(format!("store ptr {}, ptr {}", baru, fp));
                let f = self.simbol_bantu(BantuTipe::Salin, &isi);
                self.ensure_extern("declare void @jrg_salin_tunda(ptr, ptr)", "jrg_salin_tunda");
                self.emit(format!("call void @jrg_salin_tunda(ptr @{}, ptr {})", f, baru));
                return;
            }
        }
        let fv = self.load_place(fp, t);
        let baru = self.salin_dalam(&fv);
        self.simpan_slot_mentah(fp, t, &baru);
    }

    /// Stack lega (#1396), padanan `interpreter::di_stack_lega`: di awal `@tampil/sama.tipe.T`, kalau penunjuk bingkai
    /// di bawah `jrg_stack_tipis`, panggilan ini dilanjutkan di segmen stack baru lewat trampolin `@lega.*` — satu
    /// `load` dan satu bandingan untuk rantai pendek. Rantai sejuta simpul tidak lagi menghabiskan stack.
    fn prolog_lega(&mut self, jenis: BantuTipe, ty: &JrgType) {
        let (pak_ty, kembali) = match jenis {
            BantuTipe::Tampil => ("{ ptr, %JrgStr }", "%JrgStr"),
            BantuTipe::Sama => ("{ ptr, ptr, i8 }", "i8"),
            BantuTipe::Salin => return,
        };
        let bantu = super::mangle::llvm_quoted_ident(&Self::nama_bantu(jenis, ty));
        let lega = super::mangle::llvm_quoted_ident(&format!("lega.{}", Self::nama_bantu(jenis, ty)));
        // Trampolin: argumen dan hasil lewat satu paket di stack asal.
        let tubuh = match jenis {
            BantuTipe::Tampil => format!("  %p = load ptr, ptr %k\n  %r = call %JrgStr @{bantu}(ptr %p)\n\
                  %q = getelementptr inbounds {pak_ty}, ptr %k, i32 0, i32 1\n  store %JrgStr %r, ptr %q\n  ret void\n"),
            _ => format!("  %a = load ptr, ptr %k\n  %bq = getelementptr inbounds {pak_ty}, ptr %k, i32 0, i32 1\n\
                  %b = load ptr, ptr %bq\n  %r = call i8 @{bantu}(ptr %a, ptr %b)\n\
                  %q = getelementptr inbounds {pak_ty}, ptr %k, i32 0, i32 2\n  store i8 %r, ptr %q\n  ret void\n"),
        };
        self.tambah_definisi(format!("define internal void @{lega}(ptr %k) {{\n{tubuh}}}\n"));
        self.ensure_extern("declare ptr @llvm.frameaddress.p0(i32) nounwind readnone", "llvm.frameaddress.p0");
        self.ensure_extern("@jrg_stack_tipis = external global i64", "jrg_stack_tipis");
        self.ensure_extern("declare void @jrg_stack_lega(ptr, ptr)", "jrg_stack_lega");
        let pak = self.alloca_raw("lega.", pak_ty, Some(8));
        let (fa, fi, tp, ti) = (self.fresh("lega.fa."), self.fresh("lega.fi."), self.fresh("lega.tp."), self.fresh("lega.ti."));
        self.emit(format!("{fa} = call ptr @llvm.frameaddress.p0(i32 0)"));
        self.emit(format!("{fi} = ptrtoint ptr {fa} to i64"));
        self.emit(format!("{tp} = load i64, ptr @jrg_stack_tipis"));
        self.emit(format!("{ti} = icmp ult i64 {fi}, {tp}"));
        let (pindah, lanjut) = (self.fresh_label("lega.pindah"), self.fresh_label("lega.lanjut"));
        self.terminate_unlikely_true(&ti, &pindah, &lanjut);
        self.start_block(pindah);
        match jenis {
            BantuTipe::Tampil => self.emit(format!("store ptr %p, ptr {pak}")),
            _ => {
                let bq = self.fresh("lega.bq.");
                self.emit(format!("store ptr %a, ptr {pak}"));
                self.emit(format!("{bq} = getelementptr inbounds {pak_ty}, ptr {pak}, i32 0, i32 1"));
                self.emit(format!("store ptr %b, ptr {bq}"));
            }
        }
        self.emit(format!("call void @jrg_stack_lega(ptr @{lega}, ptr {pak})"));
        let (q, r) = (self.fresh("lega.q."), self.fresh("lega.r."));
        let i = if matches!(jenis, BantuTipe::Tampil) { 1 } else { 2 };
        self.emit(format!("{q} = getelementptr inbounds {pak_ty}, ptr {pak}, i32 0, i32 {i}"));
        self.emit(format!("{r} = load {kembali}, ptr {q}"));
        self.terminate(format!("ret {kembali} {r}"));
        self.start_block(lanjut);
    }

    pub(crate) fn pancarkan_bantu_tipe(&mut self, jenis: BantuTipe, ty: &JrgType) -> Result<(), String> {
        let (JrgType::Struct(n) | JrgType::Enum(n)) = ty else { return Ok(()) };
        let nama = super::mangle::llvm_quoted_ident(&Self::nama_bantu(jenis, ty));
        let nol = Span::dummy();
        let lama = self.sebaris_sekali.replace(n.clone());
        let def = match jenis {
            BantuTipe::Tampil => {
                self.mulai_fungsi_kosong(JrgType::Str);
                self.prolog_lega(jenis, ty);
                let di_bantu = std::mem::replace(&mut self.tampil_di_bantu, true);
                let v = self.load_place("%p", ty);
                let s = self.build_display_str(&v);
                self.tampil_di_bantu = di_bantu;
                let s = s?;
                self.emit_return(&s, &JrgType::Str);
                format!("define internal %JrgStr @{}(ptr %p) {{\n{}}}\n", nama, self.take_function_body())
            }
            BantuTipe::Sama => {
                self.mulai_fungsi_kosong(JrgType::I8);
                self.prolog_lega(jenis, ty);
                let a = self.load_place("%a", ty);
                let b = self.load_place("%b", ty);
                let slot = self.alloca_raw("sbt.", "i8", Some(1));
                self.emit(format!("store i8 1, ptr {}", slot));
                self.kumpul_sama(&slot, ty, &a.text, &b.text, nol)?;
                let r = self.fresh("sbtr.");
                self.emit(format!("{} = load i8, ptr {}", r, slot));
                self.terminate(format!("ret i8 {}", r));
                format!("define internal i8 @{}(ptr %a, ptr %b) {{\n{}}}\n", nama, self.take_function_body())
            }
            BantuTipe::Salin => {
                self.mulai_fungsi_kosong(JrgType::Unit);
                let di_bantu = std::mem::replace(&mut self.salin_di_bantu, true);
                let v = self.load_place("%p", ty);
                let baru = self.salin_dalam(&v);
                self.salin_di_bantu = di_bantu;
                self.emit(format!("store {} {}, ptr %p", ty.llvm_ty(), baru.text));
                self.terminate("ret void".to_string());
                format!("define internal void @{}(ptr %p) {{\n{}}}\n", nama, self.take_function_body())
            }
        };
        self.sebaris_sekali = lama;
        self.tambah_definisi(def);
        self.selesai_fungsi_kosong();
        Ok(())
    }
}

// ─── Kotak: field yang menutup siklus sebaris, disimpan di heap ──────────

impl Codegen {
    /// Penunjuk isi kotak yang tersimpan di `slot`.
    pub(crate) fn isi_kotak(&mut self, slot: &str) -> String {
        let p = self.fresh("ktk.");
        self.emit(format!("{} = load ptr, ptr {}", p, slot));
        p
    }

    /// Simpan `v` ke tempat bertipe `ty`. Tempat `Kotak` mendapat kotak BARU berisi salinan
    /// dalam `v`, jadi tidak ada dua nilai yang berbagi kotak.
    pub(crate) fn simpan_slot(&mut self, dst: &str, ty: &JrgType, v: &Val) {
        if let JrgType::Kotak(t) = ty {
            let v = self.salin_dalam(v);
            return self.simpan_kotak_baru(dst, t, &v);
        }
        self.simpan_slot_mentah(dst, ty, v)
    }

    /// Seperti `simpan_slot`, tanpa menyalin `v` (yang sudah disalin pemanggilnya).
    pub(crate) fn simpan_slot_mentah(&mut self, dst: &str, ty: &JrgType, v: &Val) {
        match ty {
            JrgType::Unit => {}
            JrgType::Kotak(t) => { let t = (**t).clone(); self.simpan_kotak_baru(dst, &t, v) }
            _ if self.nol_lewat_memset(dst, ty, v) => {}
            _ => self.emit(format!("store {} {}, ptr {}", ty.llvm_ty(), v.text, dst)),
        }
    }

    /// Agregat nol yang besar ditulis lewat `memset`: `store [16384 x double] zeroinitializer` dipecah clang -O2 per
    /// elemen, superlinear (N=16 384 36 s, N=65 536 lebih dari 10 menit). `true` kalau sudah ditulis.
    pub(crate) fn nol_lewat_memset(&mut self, dst: &str, ty: &JrgType, v: &Val) -> bool {
        if v.text != "zeroinitializer" || self.types.sizeof(ty) < 256 { return false; }
        self.ensure_extern("declare void @llvm.memset.p0.i64(ptr, i8, i64, i1)", "llvm.memset.p0.i64");
        let n = self.types.sizeof(ty);
        self.emit(format!("call void @llvm.memset.p0.i64(ptr {}, i8 0, i64 {}, i1 false)", dst, n));
        true
    }

    /// `v` sebagai nilai `Kotak(t)`: penunjuk ke kotak baru berisi salinan dalamnya.
    pub(crate) fn kotakkan_nilai(&mut self, t: &JrgType, v: &Val) -> Val {
        let slot = self.alloca_raw("ktkn.", "ptr", Some(8));
        let ty = JrgType::Kotak(Box::new(t.clone()));
        self.simpan_slot(&slot, &ty, v);
        let r = self.fresh("ktkv.");
        self.emit(format!("{} = load ptr, ptr {}", r, slot));
        Val { text: r, ty }
    }

    fn simpan_kotak_baru(&mut self, dst: &str, t: &JrgType, v: &Val) {
        self.ensure_extern("declare ptr @jrg_alloc(i64, i64)", "jrg_alloc");
        let (n, a) = (self.types.sizeof(t).max(1), self.types.alignof(t).max(1));
        let p = self.fresh("ktkb.");
        self.emit(format!("{} = call ptr @jrg_alloc(i64 {}, i64 {})", p, n, a));
        self.simpan_slot_mentah(&p, t, v);
        self.emit(format!("store ptr {}, ptr {}", p, dst));
    }
}
