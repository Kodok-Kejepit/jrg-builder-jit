// src/llvm/codegen_arena.rs — arena yang membebaskan (antrean B butir 5, langkah 2): badan loop yang terbukti tidak
// meloloskan nilai berpenyangga memulihkan kursor arena di akhir tiap putaran (`jrg_arena_simpan`/`jrg_arena_pulih`).
// Analisisnya sengaja sempit; yang tidak dikenalnya menolak. Rancangan: dokumentasi/src/llvm/arena-rancangan.md.

use crate::parser::*;

use super::codegen::Codegen;
use super::types::JrgType;

/// Bawaan murni yang boleh dipanggil di badan yang dipulihkan: tidak menyimpan apa pun di luar nilainya sendiri.
const BAWAAN_MURNI: &[&str] = &["len", "str", "int", "float", "uint", "rune", "typeof", "wok", "wok_", "panik", "range", "range_inclusive"];
const RUANG_MURNI: &[&str] = &["math", "str"];
/// Ruang builtin jembatan yang semua fungsinya biasa (tanpa callback): argumennya disalin ke `VmValue` milik pustaka jembatan
/// (alokatornya `malloc` sendiri), hasilnya lahir lewat `jrg_alloc`. Tidak ada penunjuk arena yang ditahan sesudah panggilan.
const JEMBATAN_MURNI: &[&str] = &["suara", "wokwok"];
/// Bawaan yang MENAMPILKAN argumennya (bisa memanggil `to_string` milik program).
const MERENDER: &[&str] = &["str", "wok", "wok_", "panik", "str::format", "str::pad_left", "str::pad_right", "str::center",
    "str::ljust", "str::rjust", "str::to_string"];
/// Method bawaan atas teks/larik/angka yang cuma MEMBACA atau mengembalikan nilai baru — tidak pernah menyimpan
/// argumennya ke tempat yang hidup lebih lama dari putaran. Penerima yang tipenya belum diketahui hanya boleh memanggil ini.
const METODE_MURNI: &[&str] = &["len", "is_empty", "upper", "lower", "trim", "trim_start", "trim_end", "contains",
    "starts_with", "ends_with", "char_at", "index_of", "find", "replace", "repeat", "split", "chars", "reverse",
    "substr", "abs", "floor", "ceil", "round", "sqrt", "min", "max", "pow", "to_int", "to_float", "to_string",
    "first", "last", "get", "get_or", "join", "has", "keys", "values", "count", "sum", "format", "pad_left",
    "pad_right", "center", "is_some", "is_none", "is_ok", "is_err", "unwrap_or"];
/// Method dan fungsi `arr::`/`dict::` atas WADAH NILAI (larik, dict, tuple, `Option`/`Result`) yang cuma mengembalikan nilai
/// baru: tidak menyimpan apa pun di luar hasilnya. Callback tidak lolos lewat sini (closure tidak pernah bersih).
const OPERASI_WADAH: &[&str] = &["push", "pop", "concat", "reverse", "sort", "sort_desc", "insert", "remove", "set", "swap",
    "take", "skip", "drop", "chunks", "windows", "dedup", "unique", "flatten", "zip", "enumerate", "rotate", "rotate_left",
    "rotate_right", "fill", "repeat", "product", "mean", "median", "min", "max", "sum", "contains", "index_of", "first", "last",
    "get", "get_or", "has", "keys", "values", "len", "is_empty", "union", "intersect", "difference", "merge", "new",
    "from_pairs", "unwrap", "unwrap_or", "is_some", "is_none", "is_ok", "is_err", "join"];
/// Method milik program yang dipanggil operator atau tampilan (`interpreter::operator`, hook `to_string`).
const HOOK: &[&str] = &["to_string", "add", "sub", "mul", "div", "rem", "pow", "bit_and", "bit_or", "bit_xor", "shl",
    "shr", "neg", "not", "bit_not", "eq", "cmp"];

// Memo `fungsi_bersih` yang selesai selama fungsi lain masih diperiksa (dianggap bersih sementara): kalau fungsi itu
// ternyata kotor, yang selesai sesudah ia mulai dibuang dari memo — mereka mungkin bersandar pada anggapan itu.
thread_local! {
    static URUT_MEMO: std::cell::RefCell<(usize, Vec<String>)> = const { std::cell::RefCell::new((0, Vec::new())) };
}

// `JRGC_LOG_PULIH=1`: tiap loop yang tidak dipulihkan dicetak ke stderr beserta pernyataan dan fungsi yang menahannya.
thread_local! {
    static LOG_PULIH: std::cell::RefCell<(Vec<String>, Vec<String>)> = const { std::cell::RefCell::new((Vec::new(), Vec::new())) };
}
fn log_pulih() -> bool {
    static NYALA: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *NYALA.get_or_init(|| std::env::var_os("JRGC_LOG_PULIH").is_some())
}
pub(crate) fn catat_pulih(f: impl FnOnce() -> String) {
    if !log_pulih() { return; }
    LOG_PULIH.with(|l| {
        let mut l = l.borrow_mut();
        if l.0.len() < 12 {
            let fungsi = l.1.last().cloned().unwrap_or_default();
            let mut t = f();
            if t.len() > 200 { let mut i = 200; while !t.is_char_boundary(i) { i -= 1; } t.truncate(i); t.push_str("…"); }
            l.0.push(format!("[{}] {}", fungsi, t));
        }
    });
}

impl Codegen {
    fn skalar(t: &JrgType) -> bool {
        t.is_numeric() || matches!(t, JrgType::Bool | JrgType::Rune | JrgType::Unit)
    }

    /// Nama yang terlihat DARI LUAR badan (dicek sebelum badannya diturunkan): lokal yang sudah ada, atau `var` modul.
    fn tipe_luar(&self, n: &str) -> Option<JrgType> {
        self.lookup_local(n).map(|(_, t)| t).or_else(|| self.var_global.get(&self.k(n)).map(|(_, t)| t.clone()))
    }

    /// R-arena: panggilan `jrg_alloc` dari IR lewat jalur cepat `@jrg.alok`? Cuma di sasaran berpenunjuk 8 bita, seperti
    /// pemulihan putaran (`JRGC_TANPA_ALOK_SEBARIS` mematikannya untuk mengukur).
    pub(crate) fn alok_sebaris(&self) -> bool {
        self.declared_externs.contains("jrg_alloc") && !self.options.ptr32 && self.types.lebar_ptr == 8
            && std::env::var_os("JRGC_TANPA_ALOK_SEBARIS").is_none()
    }

    /// Apakah badan loop ini boleh dipulihkan tiap putaran? Tulisan ke nama luar cuma skalar, panggilan cuma bawaan
    /// murni atau fungsi milik program yang lolos aturan yang sama, tanpa closure/goroutine/channel/`defer`.
    pub(crate) fn badan_bisa_dipulihkan(&mut self, b: &Block) -> bool {
        // IR membaca `jrg_arena` sebagai `[4 x i64]`: cuma di sasaran berpenunjuk 8 bita.
        if self.options.ptr32 || self.types.lebar_ptr != 8 || std::env::var_os("JRGC_TANPA_PULIH_ARENA").is_some() { return false; }
        // Badan yang tidak mungkin mengalokasi (hitungan angka, `char_at`) tidak dibayar dua panggilan per putaran.
        self.blok_mengalokasi(b) && self.blok_bersih(b, true)
    }

    /// Apakah badan ini MUNGKIN mengalokasi di arena? Yang pasti tidak: angka, perbandingan, baca indeks, `len`,
    /// `str::char_at`, `math::`; selain itu (dan yang tidak dikenal) dianggap mengalokasi.
    fn blok_mengalokasi(&self, b: &Block) -> bool {
        b.stmts.iter().any(|s| self.stmt_mengalokasi(s)) || b.tail.as_ref().is_some_and(|e| self.expr_mengalokasi(e))
    }

    fn stmt_mengalokasi(&self, s: &Stmt) -> bool {
        match s {
            Stmt::Let(l) => self.expr_mengalokasi(&l.init),
            Stmt::Var(v) => v.init.as_ref().is_some_and(|e| self.expr_mengalokasi(e)),
            Stmt::ShortDecl(d) => d.values.iter().any(|e| self.expr_mengalokasi(e)),
            Stmt::Expr(e) => self.expr_mengalokasi(e),
            Stmt::Assign(a) => a.values.iter().chain(a.targets.iter()).any(|e| self.expr_mengalokasi(e))
                || !matches!(a.op, AssignOp::Eq | AssignOp::PlusEq | AssignOp::MinusEq | AssignOp::StarEq)
                || a.targets.iter().any(|t| !matches!(t, Expr::Ident(..)) && !self.tulis_elemen_di_tempat(t)),
            Stmt::If(i) => self.expr_mengalokasi(&i.cond) || self.blok_mengalokasi(&i.then)
                || i.init.is_some() || i.else_ifs.iter().any(|(init, c, b)| init.is_some() || self.expr_mengalokasi(c) || self.blok_mengalokasi(b))
                || i.else_.as_ref().is_some_and(|b| self.blok_mengalokasi(b)),
            Stmt::Break(_) | Stmt::Continue(_) => false,
            Stmt::Block(b) => self.blok_mengalokasi(b),
            Stmt::While(w) => self.expr_mengalokasi(&w.cond) || self.blok_mengalokasi(&w.body),
            Stmt::Loop(l) => self.blok_mengalokasi(&l.body),
            Stmt::For(ForStmt::Range { iter, body, .. }) =>
                !matches!(&**iter, Expr::Range { .. }) || self.expr_mengalokasi(iter) || self.blok_mengalokasi(body),
            Stmt::For(ForStmt::Classic { init, cond, post, body, .. }) =>
                init.as_ref().is_some_and(|s| self.stmt_mengalokasi(s)) || cond.as_ref().is_some_and(|e| self.expr_mengalokasi(e))
                    || post.as_ref().is_some_and(|s| self.stmt_mengalokasi(s)) || self.blok_mengalokasi(body),
            Stmt::Return(r) => r.values.iter().any(|e| self.expr_mengalokasi(e)),
            _ => true,
        }
    }

    /// `a[i] = skalar` atas larik/slice skalar yang terlihat dan tidak berbagi penyangga: ditulis di tempat.
    fn tulis_elemen_di_tempat(&self, t: &Expr) -> bool {
        let Expr::Index { obj, .. } = t else { return false };
        let Expr::Ident(n, _) = &**obj else { return false };
        match self.lookup_local(n) {
            Some((_, JrgType::Array(e, _))) => Self::skalar(&e),
            Some((slot, JrgType::Slice(e))) => Self::skalar(&e) && !self.milik_lokal.contains_key(&slot),
            _ => false,
        }
    }

    fn expr_mengalokasi(&self, e: &Expr) -> bool {
        // Konversi tertulis ke tipe dasar (`x as uint`) skalar walau penebak tipe tidak menjawabnya.
        let skalar = |x: &Expr| matches!(x, Expr::Literal(LitKind::Int(_, _) | LitKind::Float(_, _) | LitKind::Bool(_) | LitKind::Rune(_), _))
            || matches!(x, Expr::Cast { ty, .. } if !super::codegen_konversi::sasaran_alamat(ty)
                && self.tipe_dari_anotasi(ty, &Default::default()).is_some_and(|t| Self::skalar(&t)))
            || self.peek_expr_type(x).is_some_and(|t| Self::skalar(&t));
        match e {
            Expr::Literal(LitKind::Str(_) | LitKind::RawStr(_), _) => false,
            Expr::Literal(..) | Expr::Ident(..) => false,
            Expr::Unary { expr, .. } | Expr::Cast { expr, .. } => self.expr_mengalokasi(expr),
            // Salah menjawab "tidak" cuma melewatkan pemulihan (aman), jadi operan yang tipenya belum diketahui (lokal
            // badan) dianggap angka; yang PASTI teks atau berpenyangga dianggap mengalokasi.
            Expr::Binary { lhs, rhs, .. } => {
                let berisi = |x: &Expr| matches!(x, Expr::Literal(LitKind::Str(_) | LitKind::RawStr(_), _))
                    || (!skalar(x) && self.peek_expr_type(x).is_some());
                berisi(lhs) || berisi(rhs) || self.expr_mengalokasi(lhs) || self.expr_mengalokasi(rhs)
            }
            Expr::Index { obj, idx, .. } => self.expr_mengalokasi(obj) || self.expr_mengalokasi(idx),
            Expr::Field { obj, .. } => self.expr_mengalokasi(obj),
            // `if`/`match`/blok di posisi pernyataan diurai sebagai ekspresi.
            Expr::If(i) => self.stmt_mengalokasi(&Stmt::If((**i).clone())),
            Expr::Block(b) => self.blok_mengalokasi(b),
            Expr::Match { scrutinee, arms, .. } => self.expr_mengalokasi(scrutinee) || arms.iter().any(|a|
                a.guard.as_ref().is_some_and(|g| self.expr_mengalokasi(g)) || match &a.body {
                    MatchBody::Expr(e) => self.expr_mengalokasi(e),
                    MatchBody::Block(b) => self.blok_mengalokasi(b),
                }),
            Expr::Call { func, args, .. } => {
                let tanpa = match &**func {
                    Expr::Ident(n, _) => matches!(n.as_str(), "len" | "int" | "float" | "uint" | "rune")
                        && self.lookup_local(n).is_none() && !self.tables.functions.contains_key(&self.k(n)),
                    Expr::PathExpr { segments, .. } => matches!(super::infer::tanpa_awalan_bawaan(segments),
                        [ns, it] if (ns == "math" || (ns == "str" && it == "char_at")) && self.unit_alias(ns).is_none()),
                    _ => false,
                };
                !tanpa || args.iter().any(|a| self.expr_mengalokasi(a))
            }
            _ => true,
        }
    }

    /// Ada method hook (operator, `to_string`) yang TIDAK bersih? Hook yang bersih boleh dipanggil bawaan dari badan
    /// yang dipulihkan, seperti fungsi milik program (`std/mesin`: `Vek2.add`, `Warna.to_string`).
    fn ada_hook(&mut self) -> bool {
        let mut hook: Vec<(String, String, std::rc::Rc<FnDecl>)> = self.tables.impls.iter()
            .flat_map(|(t, m)| m.iter().filter(|(k, _)| HOOK.contains(&k.as_str())).map(move |(k, f)| (t.clone(), k.clone(), f.clone())))
            .collect();
        hook.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        hook.iter().any(|(t, m, f)| !self.metode_bersih(t, m, f))
    }

    fn blok_bersih(&mut self, b: &Block, luar_terlihat: bool) -> bool {
        b.stmts.iter().all(|s| self.stmt_bersih(s, luar_terlihat))
            && b.tail.as_ref().map_or(true, |e| self.expr_bersih(e))
    }

    fn stmt_bersih(&mut self, s: &Stmt, luar: bool) -> bool {
        let ok = self.stmt_bersih_inti(s, luar);
        if !ok { catat_pulih(|| format!("{:?}", s)); }
        ok
    }

    fn stmt_bersih_inti(&mut self, s: &Stmt, luar: bool) -> bool {
        match s {
            Stmt::Let(l) => self.expr_bersih(&l.init),
            Stmt::Var(v) => v.init.as_ref().map_or(true, |e| self.expr_bersih(e)),
            Stmt::Const(c) => self.expr_bersih(&c.value),
            Stmt::ShortDecl(d) => d.values.iter().all(|e| self.expr_bersih(e)),
            Stmt::Expr(e) => self.expr_bersih(e),
            Stmt::Assign(a) => {
                a.targets.iter().all(|t| self.sasaran_bersih(t, luar))
                    && a.values.iter().all(|e| self.expr_bersih(e))
            }
            Stmt::If(i) => self.if_bersih(i, luar),
            Stmt::For(ForStmt::Classic { init, cond, post, body, .. }) => {
                init.as_ref().map_or(true, |s| self.stmt_bersih(s, luar))
                    && cond.as_ref().map_or(true, |e| self.expr_bersih(e))
                    && post.as_ref().map_or(true, |s| self.stmt_bersih(s, luar))
                    && self.blok_bersih(body, luar)
            }
            Stmt::For(ForStmt::Range { iter, body, .. }) => self.expr_bersih(iter) && self.blok_bersih(body, luar),
            Stmt::While(w) => self.expr_bersih(&w.cond) && self.blok_bersih(&w.body, luar),
            Stmt::Loop(l) => self.blok_bersih(&l.body, luar),
            Stmt::Match(m) => self.expr_bersih(&m.scrutinee) && m.arms.iter().all(|a| self.lengan_bersih(a, luar)),
            Stmt::Return(r) => r.values.iter().all(|e| self.expr_bersih(e)),
            Stmt::Break(_) | Stmt::Continue(_) => true,
            Stmt::Block(b) => self.blok_bersih(b, luar),
            Stmt::Spawn(_) | Stmt::Select(_) | Stmt::Defer(_) | Stmt::Fn(_) | Stmt::Error(_) => false,
        }
    }

    fn if_bersih(&mut self, i: &IfStmt, luar: bool) -> bool {
        i.init.as_ref().map_or(true, |s| self.stmt_bersih(s, luar))
            && self.expr_bersih(&i.cond) && self.blok_bersih(&i.then, luar)
            && i.else_ifs.iter().all(|(init, c, b)| init.as_ref().map_or(true, |s| self.stmt_bersih(s, luar))
                && self.expr_bersih(c) && self.blok_bersih(b, luar))
            && i.else_.as_ref().map_or(true, |b| self.blok_bersih(b, luar))
    }

    fn lengan_bersih(&mut self, a: &MatchArm, luar: bool) -> bool {
        a.guard.as_ref().map_or(true, |g| self.expr_bersih(g)) && match &a.body {
            MatchBody::Expr(e) => self.expr_bersih(e),
            MatchBody::Block(b) => self.blok_bersih(b, luar),
        }
    }

    /// Tulisan ke nama yang terlihat dari luar: cuma `x = ..`/`x += ..` atas skalar. Nama dalam badan bebas ditulis.
    fn sasaran_bersih(&mut self, t: &Expr, luar: bool) -> bool {
        let akar = |e: &Expr| -> Option<String> {
            let mut e = e;
            loop {
                match e {
                    Expr::Ident(n, _) => return Some(n.clone()),
                    Expr::Field { obj, .. } | Expr::Index { obj, .. } => e = obj,
                    _ => return None,
                }
            }
        };
        let Some(n) = akar(t) else { return false };
        if n == "_" { return true; }
        let indeks_bersih = match t {
            Expr::Index { idx, .. } => self.expr_bersih(idx),
            _ => true,
        };
        let tipe = if luar { self.tipe_luar(&n) } else { self.var_global.get(&self.k(&n)).map(|(_, t)| t.clone()) };
        // Mode pembawa: lokal luar bukan-skalar yang bisa dievakuasi boleh ditulis lewat jalur apa pun; tiap indeks di
        // jalurnya tetap harus bersih.
        if luar && self.kumpul_pembawa.is_some() {
            if let Some(ty) = &tipe {
                if !Self::skalar(ty) && self.lookup_local(&n).is_some() && !self.evakuabel(ty) {
                    catat_pulih(|| format!("pembawa `{}` bertipe {:?} tidak bisa dievakuasi", n, ty));
                }
                if !Self::skalar(ty) && self.lookup_local(&n).is_some() && self.evakuabel(ty) {
                    if !self.jalur_bersih(t) { return false; }
                    let k = self.kumpul_pembawa.get_or_insert_with(Vec::new);
                    if !k.contains(&n) { k.push(n); }
                    return true;
                }
            }
        }
        match tipe {
            None => indeks_bersih,
            Some(ty) if matches!(t, Expr::Ident(..)) => Self::skalar(&ty),
            // `luar[i] = skalar` atas larik skalar menulis di tempat tanpa alokasi. Slice yang masih berbagi
            // penyangga (bendera CoW) disalin saat ditulis — salinannya lahir sesudah titik simpan, jadi tidak.
            Some(ty) => match (t, &ty) {
                (Expr::Index { obj, .. }, JrgType::Array(e, _)) if matches!(**obj, Expr::Ident(..)) => Self::skalar(e) && indeks_bersih,
                (Expr::Index { obj, .. }, JrgType::Slice(e)) if matches!(**obj, Expr::Ident(..)) =>
                    Self::skalar(e) && indeks_bersih
                        && self.lookup_local(&n).is_some_and(|(slot, _)| !self.milik_lokal.contains_key(&slot)),
                _ => false,
            },
        }
    }

    pub(crate) fn expr_bersih(&mut self, e: &Expr) -> bool {
        let ok = self.expr_bersih_inti(e);
        if !ok && log_pulih() {
            match e {
                Expr::Method { obj, method, .. } => {
                    let t = self.peek_expr_type(obj);
                    catat_pulih(|| format!("method `{}` atas {:?}", method, t));
                }
                Expr::Call { func, .. } => catat_pulih(|| format!("panggilan {:?}", func)),
                _ => {}
            }
        }
        ok
    }

    fn expr_bersih_inti(&mut self, e: &Expr) -> bool {
        match e {
            // Jalur sebagai nilai (`E::V`, konstanta modul) cuma dibaca.
            Expr::Literal(..) | Expr::Ident(..) | Expr::PathExpr { .. } => true,
            // Batas rentang bisa memanggil fungsi yang menyimpan ke luar putaran (AGI-20261118-11).
            Expr::Range { lo, hi, .. } => lo.as_ref().map_or(true, |x| self.expr_bersih(x))
                && hi.as_ref().map_or(true, |x| self.expr_bersih(x)),
            Expr::Unary { expr, .. } | Expr::Cast { expr, .. } | Expr::Field { obj: expr, .. } => self.expr_bersih(expr),
            Expr::Binary { lhs, rhs, .. } => self.expr_bersih(lhs) && self.expr_bersih(rhs)
                && (!self.ada_hook() || (self.tampil_polos(lhs) && self.tampil_polos(rhs))),
            Expr::Ternary { cond, then, else_, .. } => self.expr_bersih(cond) && self.expr_bersih(then) && self.expr_bersih(else_),
            Expr::Index { obj, idx, .. } => self.expr_bersih(obj) && self.expr_bersih(idx),
            Expr::Slice { obj, lo, hi, .. } => self.expr_bersih(obj)
                && lo.as_ref().map_or(true, |x| self.expr_bersih(x)) && hi.as_ref().map_or(true, |x| self.expr_bersih(x)),
            Expr::Array { elems, .. } | Expr::Tuple { elems, .. } => elems.iter().all(|x| self.expr_bersih(x)),
            Expr::Block(b) => self.blok_bersih(b, true),
            Expr::If(i) => self.if_bersih(i, true),
            Expr::Match { scrutinee, arms, .. } => self.expr_bersih(scrutinee) && arms.iter().all(|a| self.lengan_bersih(a, true)),
            // Templat dan `str`/`wok` memanggil hook tampilan milik tipe: cuma skalar dan teks.
            Expr::Template { parts, .. } => parts.iter().all(|p| match p {
                TemplatePart::Text(_) => true,
                TemplatePart::Expr(x) => self.expr_bersih(x) && self.tampil_polos(x),
            }),
            Expr::Method { obj, method, args, .. } => {
                let tipe = self.peek_expr_type(obj);
                // Pegangan kanvas: keadaannya di `malloc` (runtime "dua arena"), argumennya cuma dibaca.
                if let Some(JrgType::Struct(nama)) = &tipe {
                    if nama == super::codegen_kanvas::LABEL_KANVAS {
                        return super::codegen_kanvas::metode_kanvas(method)
                            && self.expr_bersih(obj) && args.iter().all(|x| self.expr_bersih(x) && self.tampil_polos(x));
                    }
                }
                // Method milik program atas struct: diperiksa seperti fungsi milik program (`self` nama dalam).
                if let Some(JrgType::Struct(nama)) = &tipe {
                    // Instans generik (`Game$Main`): method-nya terdaftar atas nama dasarnya.
                    let f = self.tables.impls.get(nama).or_else(|| self.tables.impls.get(super::generik::dasar(nama)))
                        .and_then(|m| m.get(method)).cloned();
                    return match f {
                        Some(f) => self.expr_bersih(obj) && args.iter().all(|x| self.expr_bersih(x))
                            && self.metode_bersih(nama, method, &f),
                        None => false,
                    };
                }
                if tipe.is_none() {
                    // Penerima lokal badan (tipenya belum diketahui): tiap method program bernama sama harus bersih;
                    // tanpa itu ia method bawaan, murni kecuali yang merender di program yang punya hook.
                    let calon: Vec<(String, std::rc::Rc<FnDecl>)> = self.tables.impls.iter()
                        .filter_map(|(t, m)| m.get(method).map(|f| (format!("{}::{}", t, method), f.clone()))).collect();
                    let dasar = self.expr_bersih(obj) && args.iter().all(|x| self.expr_bersih(x) && self.tampil_polos(x));
                    // Method BAWAAN: cuma yang terbukti tidak menyimpan argumennya ke luar putaran; `send` ke channel luar
                    // dulu lolos lalu teksnya tertimpa putaran berikutnya (AGI-20261118-11). Yang tak dikenal = tidak bersih.
                    if calon.is_empty() {
                        return dasar && METODE_MURNI.contains(&method.as_str())
                            && (!self.ada_hook() || !matches!(method.as_str(), "to_string" | "format" | "pad_left" | "pad_right" | "center"));
                    }
                    return dasar && calon.iter().all(|(n, f)| {
                        let (t, m) = n.rsplit_once("::").unwrap_or((n.as_str(), ""));
                        let (t, m) = (t.to_string(), m.to_string());
                        self.metode_bersih(&t, &m, f)
                    });
                }
                // Enum milik program: method-nya diperiksa seperti fungsi; `Option`/`Result` dan wadah lain memakai bawaan.
                if let Some(JrgType::Enum(nama)) = &tipe {
                    if let Some(f) = self.tables.impls.get(nama).or_else(|| self.tables.impls.get(super::generik::dasar(nama)))
                        .and_then(|m| m.get(method)).cloned() {
                        return self.expr_bersih(obj) && args.iter().all(|x| self.expr_bersih(x))
                            && self.metode_bersih(nama, method, &f);
                    }
                }
                let wadah = tipe.as_ref().is_some_and(|t| matches!(t, JrgType::Slice(_) | JrgType::Array(..) | JrgType::Dict(_)
                    | JrgType::Tuple(_) | JrgType::Enum(_)));
                if wadah && !self.ada_hook() && (OPERASI_WADAH.contains(&method.as_str()) || METODE_MURNI.contains(&method.as_str())) {
                    return self.expr_bersih(obj) && args.iter().all(|x| self.expr_bersih(x));
                }
                let polos = tipe.is_some_and(|t| Self::skalar(&t) || t == JrgType::Str);
                polos && self.expr_bersih(obj) && args.iter().all(|x| self.expr_bersih(x) && self.tampil_polos(x))
            }
            Expr::Struct { fields, spread: None, .. } => fields.iter().all(|f| self.expr_bersih(&f.value)),
            Expr::Call { func, args, .. } => self.panggilan_bersih(func, args),
            // Closure: badan dan tangkapannya diperiksa penjaga tingkat program; lingkungannya yang terbawa ke luar
            // putaran membatalkan evakuasi (`jrg_evak_cek`).
            Expr::Closure { .. } => self.penjaga_program(),
            _ => false,
        }
    }

    /// Nilai yang ditampilkan atau dioperasikan tanpa hook milik program: program tanpa hook, atau skalar/teks.
    fn tampil_polos(&mut self, e: &Expr) -> bool {
        !self.ada_hook() || matches!(e, Expr::Literal(..))
            || self.peek_expr_type(e).is_some_and(|t| Self::skalar(&t) || t == JrgType::Str)
    }

    fn panggilan_bersih(&mut self, func: &Expr, args: &[Expr]) -> bool {
        if !args.iter().all(|a| self.expr_bersih(a)) { return false; }
        match func {
            Expr::Ident(n, _) => {
                // `fn` bersarang membayangi fungsi tingkat atas DAN bawaan (`fn len`): badannya tidak diperiksa (AGI-20261202-05).
                if self.cari_fn_bersarang(n).is_some() { return false; }
                // Lewat nilai fungsi: penjaga tingkat program (arena-rancangan E3).
                if let Some((_, t)) = self.lookup_local(n) {
                    // Lokal bertag yang dipanggil (parameter tanpa anotasi) juga nilai fungsi saat jalan.
                    return matches!(t, JrgType::Fn(..) | JrgType::Any) && self.penjaga_program();
                }
                if let Some(f) = self.tables.functions.get(&self.k(n)).cloned() { return self.fungsi_bersih(n, &f); }
                // Konstruktor cuma membungkus argumennya: `Some(x)`, `Ok(x)`, varian telanjang milik program.
                if matches!(n.as_str(), "Some" | "Ok" | "Err") || self.enum_punya_varian(n, false).len() == 1 { return true; }
                if BAWAAN_MURNI.contains(&n.as_str()) {
                    return !MERENDER.contains(&n.as_str()) || args.iter().all(|a| self.tampil_polos(a));
                }
                // Bukan lokal kini, bukan fungsi, bukan bawaan: parameter atau lokal fungsi yang sedang diperiksa,
                // jadi nilai fungsi.
                !super::codegen_arena_penjaga::nama_bawaan(n) && self.penjaga_program()
            }
            Expr::PathExpr { segments, .. } => {
                let s = super::infer::tanpa_awalan_bawaan(segments);
                // `alias::E::V(..)`: konstruktor varian enum milik modul.
                if let [alias, e, v] = s {
                    return self.unit_alias(alias).is_some() && self.enum_punya_varian(v, false).iter()
                        .any(|n| crate::ruang_tipe::bersih(super::generik::dasar(n)) == e.as_str());
                }
                let [ns, item] = s else { return false };
                // `E::V(..)`, `Option::Some(..)`: konstruktor varian.
                if matches!(ns.as_str(), "Option" | "Result") && matches!(item.as_str(), "Some" | "Ok" | "Err") { return true; }
                if self.enum_punya_varian(item, false).iter().any(|e| super::generik::dasar(e) == ns.as_str()) { return true; }
                let nama = format!("{}::{}", ns, item);
                // `canvas::m(c, ..)`: keadaan kanvas di `malloc`, bukan arena nilai (arena-rancangan E3). `Canvas::new`
                // tidak: tiap putaran akan menambah kanvas yang tak pernah dilepas.
                if ns == "canvas" && self.unit_alias(ns).is_none() {
                    return (super::codegen_kanvas::metode_kanvas(item) || matches!(item.as_str(), "punya_jendela" | "layar_sentuh" | "nama_tombol"))
                        && args.iter().all(|a| self.tampil_polos(a));
                }
                // `alias::f(..)`: fungsi milik modul, badannya diperiksa di unitnya.
                if let Some(u) = self.unit_alias(ns) {
                    if item.starts_with('_') { return false; }
                    return match self.tables.functions.get(&super::modul::kunci(u, item)).cloned() {
                        Some(f) => self.dengan_unit(u, |cg| cg.fungsi_bersih(item, &f)),
                        None => false,
                    };
                }
                if JEMBATAN_MURNI.contains(&ns.as_str()) && self.unit_alias(ns).is_none() { return true; }
                if matches!(ns.as_str(), "arr" | "dict") && self.unit_alias(ns).is_none() {
                    return !self.ada_hook() && OPERASI_WADAH.contains(&item.as_str());
                }
                RUANG_MURNI.contains(&ns.as_str()) && self.unit_alias(ns).is_none()
                    && (!MERENDER.contains(&nama.as_str()) || args.iter().all(|a| self.tampil_polos(a)))
            }
            _ => false,
        }
    }

    /// Fungsi milik program yang dipanggil dari badan yang dipulihkan: badannya lolos aturan yang sama, dengan semua
    /// parameternya nama dalam (salinan atau pinjaman, tidak pernah ditulis ke luar). Rekursi dianggap bersih.
    pub(crate) fn fungsi_bersih(&mut self, n: &str, f: &FnDecl) -> bool {
        let kunci = self.k(n);
        if let Some(&b) = self.fungsi_bersih_memo.get(&kunci) {
            if !b { catat_pulih(|| format!("fungsi `{}` tidak bersih (memo)", n)); }
            return b;
        }
        self.fungsi_bersih_memo.insert(kunci.clone(), true);
        let mulai = URUT_MEMO.with(|u| { let mut u = u.borrow_mut(); u.0 += 1; u.1.len() });
        if log_pulih() { LOG_PULIH.with(|l| l.borrow_mut().1.push(n.to_string())); }
        // Lokal PEMANGGIL disembunyikan: tanpa itu `self`/parameter di badan ini dibaca bertipe lokal pemanggil yang
        // kebetulan bernama sama, dan method-nya dicari di tipe yang salah. Tanpa tipe, aturannya yang paling ketat.
        let lokal_pemanggil = std::mem::replace(&mut self.locals, vec![std::collections::HashMap::new()]);
        // Nilai default parameter dihitung di dalam fungsinya, jadi ikut diperiksa (AGI-20261118-11).
        let ok = f.params.iter().all(|p| p.default.as_ref().map_or(true, |d| self.expr_bersih(d)))
            && match &*f.body {
                FnBody::Block(b) => self.blok_bersih(b, false),
                FnBody::Expr(e) => self.expr_bersih(e),
                FnBody::Abstrak => false,
            };
        self.locals = lokal_pemanggil;
        if log_pulih() { LOG_PULIH.with(|l| { l.borrow_mut().1.pop(); }); }
        if !ok { catat_pulih(|| format!("fungsi `{}` tidak bersih", n)); }
        let bersandar = URUT_MEMO.with(|u| {
            let mut u = u.borrow_mut();
            u.0 -= 1;
            let n = u.1.len();
            let ikut = if ok { Vec::new() } else { u.1.split_off(mulai.min(n)) };
            u.1.push(kunci.clone());
            if u.0 == 0 { u.1.clear(); }
            ikut
        });
        for k in bersandar {
            if self.fungsi_bersih_memo.get(&k) == Some(&true) { self.fungsi_bersih_memo.remove(&k); }
        }
        self.fungsi_bersih_memo.insert(kunci, ok);
        ok
    }

    /// Method milik tipe `t`: badannya berjalan di unit pemilik tipenya.
    fn metode_bersih(&mut self, t: &str, m: &str, f: &FnDecl) -> bool {
        let u = self.tables.unit_tipe.get(super::generik::dasar(t)).copied().unwrap_or(0);
        self.dengan_unit(u, |cg| cg.fungsi_bersih(&format!("{}::{}", t, m), f))
    }

    /// Awal badan loop yang bersih: kursor dan chunk arena (`jrg_arena` field 0 dan 3) dibaca langsung ke dua slot.
    pub(crate) fn simpan_putaran(&mut self) -> String {
        if self.declared_externs.insert("jrg_arena".to_string()) {
            self.extern_decls.push("@jrg_arena = external global [4 x i64]".to_string());
        }
        let t = self.alloca_raw("titik.", "[2 x i64]", Some(8));
        for (dari, ke) in [(0, 0), (3, 1)] {
            let (p, v, q) = (self.fresh("arp."), self.fresh("arv."), self.fresh("arq."));
            self.emit(format!("{} = getelementptr [4 x i64], ptr @jrg_arena, i64 0, i64 {}", p, dari));
            self.emit(format!("{} = load i64, ptr {}", v, p));
            self.emit(format!("{} = getelementptr [2 x i64], ptr {}, i64 0, i64 {}", q, t, ke));
            self.emit(format!("store i64 {}, ptr {}", v, q));
        }
        t
    }

    /// Ujung putaran: kalau kursor atau chunk bergerak (ada yang dialokasi), kursor kembali ke titik simpan dan kapasitas
    /// lokal yang lahir di badan ini dilupakan (alamatnya bisa jadi milik penyangga lain sesudah pemulihan).
    pub(crate) fn pulihkan_putaran(&mut self, titik: &str, kap_badan: &[String]) {
        self.ensure_extern("declare void @jrg_arena_pulih_ke(i64, i64) nounwind", "jrg_arena_pulih_ke");
        let mut nilai = Vec::new();
        for (dari, ke) in [(0, 0), (3, 1)] {
            let (p, v, q, s) = (self.fresh("arp."), self.fresh("arv."), self.fresh("arq."), self.fresh("ars."));
            self.emit(format!("{} = getelementptr [4 x i64], ptr @jrg_arena, i64 0, i64 {}", p, dari));
            self.emit(format!("{} = load i64, ptr {}", v, p));
            self.emit(format!("{} = getelementptr [2 x i64], ptr {}, i64 0, i64 {}", q, titik, ke));
            self.emit(format!("{} = load i64, ptr {}", s, q));
            nilai.push((v, s));
        }
        let (b1, b2, b) = (self.fresh("arb."), self.fresh("arb."), self.fresh("arb."));
        self.emit(format!("{} = icmp ne i64 {}, {}", b1, nilai[0].0, nilai[0].1));
        self.emit(format!("{} = icmp ne i64 {}, {}", b2, nilai[1].0, nilai[1].1));
        self.emit(format!("{} = or i1 {}, {}", b, b1, b2));
        let (lambat, usai) = (self.fresh_label("arena.lambat."), self.fresh_label("arena.usai."));
        self.terminate(format!("br i1 {}, label %{}, label %{}, !prof !0", b, lambat, usai));
        self.start_block(lambat);
        if std::env::var_os("JRGC_TANPA_PULIH_SEBARIS").is_none() {
            self.ensure_extern("@jrg_teks_memo_p = external global ptr\n@jrg_teks_memo_l = external global i64\n\
                @jrg_teks_memo_n = external global i64", "global.teks_memo");
            self.ensure_extern("@jrg_pulih_cepat = external global i8\n@jrg_arena_gen = external global i64\n\
                @jrg_titipan_n = external global i64\n@jrg_indeks_n = external global i64\n\
                @jrg_char_cursor = external global ptr", "global.pulih_sebaris");
            if self.declared_externs.insert("jrg.pulih".to_string()) { self.tambah_definisi(DEFINISI_PULIH.to_string()); }
            self.emit(format!("call void @jrg.pulih(i64 {}, i64 {})", nilai[0].1, nilai[1].1));
        } else {
            self.emit(format!("call void @jrg_arena_pulih_ke(i64 {}, i64 {})", nilai[0].1, nilai[1].1));
        }
        // Alamat yang dipulihkan akan dipakai ulang: memo jumlah karakter fungsi ini menunjuk teks lama (AGI-20261119-50).
        let (lp, ll, _) = self.memo_lokal();
        self.emit(format!("store ptr null, ptr {}", lp));
        self.emit(format!("store i64 -1, ptr {}", ll));
        // Kursor UTF-8 cuma ada kalau badan ini (ditulis sebelum blok pemulih) membaca karakter non-ASCII.
        if self.kursor_teks_lokal.as_ref().map_or(false, |k| self.entry_allocas.iter().any(|l| l.starts_with(&format!("  {} =", k)))) {
            let kur = self.kursor_teks();
            self.emit(format!("store ptr null, ptr {}", kur));
        }
        for k in kap_badan { self.emit(format!("store {{ ptr, i64 }} zeroinitializer, ptr {}", k)); }
        self.terminate(format!("br label %{}", usai));
        self.start_block(usai);
    }

    /// Badan loop, dengan pemulihan arena kalau `badan_bisa_dipulihkan`. Dipanggil sesudah `LoopCtx`-nya didorong:
    /// ujung badan dan `continue` lewat satu blok pemulih, yang ditulis terakhir supaya daftar kapasitasnya lengkap.
    pub(crate) fn badan_loop(&mut self, body: &Block) -> Result<(), String> {
        if log_pulih() { LOG_PULIH.with(|l| l.borrow_mut().0.clear()); }
        if !self.badan_bisa_dipulihkan(body) {
            return match self.pembawa_loop(body) {
                Some(pembawa) => self.badan_loop_pembawa(body, &pembawa),
                None => {
                    if log_pulih() && self.blok_mengalokasi(body) {
                        let alasan = LOG_PULIH.with(|l| std::mem::take(&mut l.borrow_mut().0));
                        eprintln!("jrgc pulih: loop (unit {}, self {:?}, bita {}..{}) tidak dipulihkan:", self.unit_kini,
                                  self.cur_self_ty, body.span.lo.0, body.span.hi.0);
                        for a in alasan { eprintln!("  {}", a); }
                    }
                    self.codegen_stmt_block(body)
                }
            };
        }
        let titik = self.simpan_putaran();
        let pulih = self.fresh_label("arena.pulih.");
        let kap_sebelum: std::collections::HashSet<String> = self.kap_tumbuh.values().cloned().collect();
        let lanjut = match self.loop_stack.last_mut() {
            Some(c) => std::mem::replace(&mut c.continue_bb, pulih.clone()),
            None => return Err("badan_loop tanpa LoopCtx".to_string()),
        };
        let r = self.codegen_stmt_block(body);
        if let Some(c) = self.loop_stack.last_mut() { c.continue_bb = lanjut.clone(); }
        r?;
        if !self.is_terminated() { self.terminate(format!("br label %{}", pulih)); }
        let kap: Vec<String> = self.kap_tumbuh.values().filter(|k| !k.starts_with('@') && !kap_sebelum.contains(*k)).cloned().collect();
        self.start_block(pulih);
        self.pulihkan_putaran(&titik, &kap);
        self.terminate(format!("br label %{}", lanjut));
        Ok(())
    }

    /// Bisa dievakuasi penjelajah E2: skalar, teks, larik/slice, tuple dan struct yang isinya juga begitu.
    pub(crate) fn evakuabel(&self, t: &JrgType) -> bool { self.evakuabel_d(t, 0, &mut Vec::new()) }

    /// `jalan`: tipe isi `Kotak` yang sedang diperiksa — siklus lewat `Kotak` berarti bisa (ko-induktif).
    fn evakuabel_d(&self, t: &JrgType, d: u8, jalan: &mut Vec<String>) -> bool {
        if d > 16 { return false; }
        match t {
            JrgType::Kotak(isi) => {
                let k = isi.mangle_frag();
                if jalan.contains(&k) { return true; }
                jalan.push(k);
                let r = self.evakuabel_d(isi, d + 1, jalan);
                jalan.pop();
                r
            }
            _ if Self::skalar(t) => true,
            JrgType::Str | JrgType::Nil | JrgType::Fn(..) | JrgType::Any => true,
            JrgType::Array(e, _) | JrgType::Slice(e) => self.evakuabel_d(e, d + 1, jalan),
            JrgType::Tuple(ts) => ts.iter().all(|x| self.evakuabel_d(x, d + 1, jalan)),
            JrgType::Struct(n) => self.types.structs.get(n).is_some_and(|l| l.fields.iter().all(|f| self.evakuabel_d(&f.1, d + 1, jalan))),
            JrgType::Dict(v) => self.evakuabel_d(v, d + 1, jalan),
            JrgType::Enum(n) => self.types.enums.get(n).is_some_and(|l| l.variants.iter()
                .all(|x| x.payload.field_types().iter().all(|t| self.evakuabel_d(t, d + 1, jalan)))),
            _ => false,
        }
    }

    /// Tiap indeks di jalur sasaran (`x.a[f(i)].b`) bersih.
    fn jalur_bersih(&mut self, t: &Expr) -> bool {
        match t {
            Expr::Ident(..) => true,
            Expr::Field { obj, .. } => self.jalur_bersih(obj),
            Expr::Index { obj, idx, .. } => self.expr_bersih(idx) && self.jalur_bersih(obj),
            _ => false,
        }
    }

    /// Mode pembawa (arena-rancangan langkah 3): badan yang bersih KECUALI menulis lokal luar yang bisa dievakuasi.
    fn pembawa_loop(&mut self, b: &Block) -> Option<Vec<(String, String, JrgType)>> {
        if self.options.ptr32 || self.types.lebar_ptr != 8 || std::env::var_os("JRGC_TANPA_PULIH_ARENA").is_some()
            || std::env::var_os("JRGC_TANPA_PEMBAWA").is_some() { return None; }
        if !self.blok_mengalokasi(b) { return None; }
        self.kumpul_pembawa = Some(Vec::new());
        let bersih = self.blok_bersih(b, true);
        let nama = self.kumpul_pembawa.take().unwrap_or_default();
        if !bersih || nama.is_empty() { return None; }
        let mut hasil = Vec::new();
        for n in nama {
            let (slot, ty) = self.lookup_local(&n)?;
            hasil.push((n, slot, ty));
        }
        // Pembawa tanpa penyangga (struct berisi angka) tidak menahan sampah apa pun: pemeriksaan ambang tiap putaran
        // cuma biaya (`struct_particles` 0,66 → 1,0 s). Perilaku lama dipertahankan.
        if !hasil.iter().any(|(_, _, t)| self.perlu_jelajah(t)) { return None; }
        Some(hasil)
    }

    /// Badan loop pembawa: titik diambil sekali per masuk loop; di ujung putaran, kalau sampah sejak titik melewati
    /// ambangnya, pembawa dievakuasi lalu arena dipulihkan (`jrg_evak_*`).
    fn badan_loop_pembawa(&mut self, body: &Block, pembawa: &[(String, String, JrgType)]) -> Result<(), String> {
        if self.declared_externs.insert("jrg_arena".to_string()) {
            self.extern_decls.push("@jrg_arena = external global [4 x i64]".to_string());
        }
        for (d, n) in [("declare i1 @jrg_evak_perlu(ptr, ptr)", "jrg_evak_perlu"), ("declare void @jrg_evak_mulai(ptr)", "jrg_evak_mulai"),
                       ("declare ptr @jrg_evak_salin(ptr, i64)", "jrg_evak_salin"), ("declare ptr @jrg_evak_salin_kap(ptr, i64, i64, ptr)", "jrg_evak_salin_kap"), ("declare i1 @jrg_evak_tengah()", "jrg_evak_tengah"),
                       ("declare void @jrg_evak_selesai(ptr, ptr)", "jrg_evak_selesai")] { self.ensure_extern(d, n); }
        let titik = self.alloca_raw("evt.", "[2 x i64]", Some(8));
        let sah = self.alloca_raw("evs.", "i64", Some(8));
        self.entry_allocas.push(format!("  store i64 0, ptr {}", sah));
        let ambang = self.alloca_raw("eva.", "i64", Some(8));
        // Titik diambil di putaran pertama sesudah masuk; pintu keluar loop me-resetnya.
        let (ambil, mulai) = (self.fresh_label("evak.ambil."), self.fresh_label("evak.badan."));
        let v = self.fresh("evv.");
        self.emit(format!("{} = load i64, ptr {}", v, sah));
        let c = self.fresh("evc.");
        self.emit(format!("{} = icmp eq i64 {}, 0", c, v));
        self.terminate(format!("br i1 {}, label %{}, label %{}", c, ambil, mulai));
        self.start_block(ambil);
        for (dari, ke) in [(0, 0), (3, 1)] {
            let (p, x, q) = (self.fresh("evp."), self.fresh("evx."), self.fresh("evq."));
            self.emit(format!("{} = getelementptr [4 x i64], ptr @jrg_arena, i64 0, i64 {}", p, dari));
            self.emit(format!("{} = load i64, ptr {}", x, p));
            self.emit(format!("{} = getelementptr [2 x i64], ptr {}, i64 0, i64 {}", q, titik, ke));
            self.emit(format!("store i64 {}, ptr {}", x, q));
        }
        self.emit(format!("store i64 1, ptr {}", sah));
        self.emit(format!("store i64 1048576, ptr {}", ambang));
        self.terminate(format!("br label %{}", mulai));
        self.start_block(mulai);
        let kedalaman = self.loop_stack.len().saturating_sub(1);
        if let Some(c) = self.loop_stack.last() {
            self.saat_mulai_blok.entry(c.break_bb.clone()).or_default().push(format!("  store i64 0, ptr {}", sah));
        }
        self.pembawa_aktif.insert(kedalaman, sah.clone());
        let pulih = self.fresh_label("evak.pulih.");
        let kap_sebelum: std::collections::HashSet<String> = self.kap_tumbuh.values().cloned().collect();
        let lanjut = match self.loop_stack.last_mut() {
            Some(c) => std::mem::replace(&mut c.continue_bb, pulih.clone()),
            None => return Err("badan_loop tanpa LoopCtx".to_string()),
        };
        let r = self.codegen_stmt_block(body);
        if let Some(c) = self.loop_stack.last_mut() { c.continue_bb = lanjut.clone(); }
        self.pembawa_aktif.remove(&kedalaman);
        r?;
        if !self.is_terminated() { self.terminate(format!("br label %{}", pulih)); }
        let kap: Vec<String> = self.kap_tumbuh.iter()
            .filter(|(_, k)| !k.starts_with('@') && !kap_sebelum.contains(*k))
            .map(|(_, k)| k.clone()).collect();
        self.start_block(pulih);
        let (evak, balik, akhir, usai) = (self.fresh_label("evak.keluar."), self.fresh_label("evak.balik."),
                                          self.fresh_label("evak.akhir."), self.fresh_label("evak.usai."));
        let perlu = self.fresh("evn.");
        self.emit(format!("{} = call i1 @jrg_evak_perlu(ptr {}, ptr {})", perlu, titik, ambang));
        self.terminate(format!("br i1 {}, label %{}, label %{}, !prof !0", perlu, evak, usai));
        self.start_block(evak);
        self.emit(format!("call void @jrg_evak_mulai(ptr {})", titik));
        for (_, slot, ty) in pembawa { self.evak_tempat(slot, ty); }
        self.kuras_evak_kotak();
        let ok = self.fresh("evo.");
        self.emit(format!("{} = call i1 @jrg_evak_tengah()", ok));
        self.terminate(format!("br i1 {}, label %{}, label %{}", ok, balik, akhir));
        self.start_block(balik);
        for (_, slot, ty) in pembawa {
            match (ty, self.kap_tumbuh.get(slot).cloned()) {
                (JrgType::Slice(e), Some(kap)) => self.evak_slice_kap(slot, e, &kap),
                _ => self.evak_tempat(slot, ty),
            }
        }
        self.kuras_evak_kotak();
        // Alamat lama sudah dilepas: memo teks, kursor UTF-8, dan kapasitas lokal yang menunjuk ke sana dilupakan.
        let (lp, ll, _) = self.memo_lokal();
        self.emit(format!("store ptr null, ptr {}", lp));
        self.emit(format!("store i64 -1, ptr {}", ll));
        if self.kursor_teks_lokal.as_ref().map_or(false, |k| self.entry_allocas.iter().any(|l| l.starts_with(&format!("  {} =", k)))) {
            let kur = self.kursor_teks();
            self.emit(format!("store ptr null, ptr {}", kur));
        }
        for k in &kap { self.emit(format!("store {{ ptr, i64 }} zeroinitializer, ptr {}", k)); }
        self.terminate(format!("br label %{}", akhir));
        self.start_block(akhir);
        self.emit(format!("call void @jrg_evak_selesai(ptr {}, ptr {})", titik, ambang));
        self.terminate(format!("br label %{}", usai));
        self.start_block(usai);
        self.terminate(format!("br label %{}", lanjut));
        Ok(())
    }

    /// Penjelajah evakuasi atas nilai di `tempat`: tiap penyangga yang harus pindah disalin dan penunjuknya diganti.
    fn evak_tempat(&mut self, tempat: &str, ty: &JrgType) {
        match ty {
            JrgType::Str | JrgType::Slice(_) => {
                let (pp, lp) = (self.fresh("evpp."), self.fresh("evlp."));
                self.emit(format!("{} = getelementptr {{ ptr, i64 }}, ptr {}, i32 0, i32 0", pp, tempat));
                self.emit(format!("{} = getelementptr {{ ptr, i64 }}, ptr {}, i32 0, i32 1", lp, tempat));
                let (p, n) = (self.fresh("evpv."), self.fresh("evnv."));
                self.emit(format!("{} = load ptr, ptr {}", p, pp));
                self.emit(format!("{} = load i64, ptr {}", n, lp));
                let byte = match ty {
                    JrgType::Slice(e) => {
                        let (g, b) = (self.fresh("evg."), self.fresh("evb."));
                        self.emit(format!("{} = getelementptr {}, ptr null, i64 {}", g, e.llvm_ty(), n));
                        self.emit(format!("{} = ptrtoint ptr {} to i64", b, g));
                        b
                    }
                    _ => n.clone(),
                };
                let baru = self.fresh("evbaru.");
                self.emit(format!("{} = call ptr @jrg_evak_salin(ptr {}, i64 {})", baru, p, byte));
                self.emit(format!("store ptr {}, ptr {}", baru, pp));
                if let JrgType::Slice(e) = ty {
                    if self.perlu_jelajah(e) { let e = (**e).clone(); self.evak_tiap(&baru, &n, &e); }
                }
            }
            // Nilai fungsi: kodenya statis; lingkungan closure tidak bisa disalin, jadi yang lahir sesudah titik
            // membatalkan evakuasi (`jrg_evak_cek`).
            JrgType::Fn(..) => {
                self.ensure_extern("declare void @jrg_evak_cek(ptr)", "jrg_evak_cek");
                let (ep, ev) = (self.fresh("evfe."), self.fresh("evfv."));
                self.emit(format!("{} = getelementptr %JrgFn, ptr {}, i32 0, i32 1", ep, tempat));
                self.emit(format!("{} = load ptr, ptr {}", ev, ep));
                self.emit(format!("call void @jrg_evak_cek(ptr {})", ev));
            }
            // Nilai bertag: tag dibaca saat jalan (`jrg_evak_any`), isi tipe buram lewat `@jrg_evak_buram` (E4).
            JrgType::Any => {
                self.pakai_evak_buram = true;
                self.ensure_extern("declare void @jrg_evak_any(ptr, ptr)", "jrg_evak_any");
                self.ensure_extern("declare void @jrg_evak_cek(ptr)", "jrg_evak_cek");
                self.emit(format!("call void @jrg_evak_any(ptr {}, ptr @jrg_evak_buram)", tempat));
            }
            JrgType::Array(e, n) if *n > 0 && self.perlu_jelajah(e) => {
                let e = (**e).clone();
                let p = self.fresh("evap.");
                self.emit(format!("{} = getelementptr {}, ptr {}, i64 0, i64 0", p, ty.llvm_ty(), tempat));
                self.evak_tiap(&p, &n.to_string(), &e);
            }
            JrgType::Tuple(ts) => {
                let ts = ts.clone();
                for (i, t) in ts.iter().enumerate() {
                    if !self.perlu_jelajah(t) { continue; }
                    let fp = self.fresh("evtp.");
                    self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 {}", fp, ty.llvm_ty(), tempat, i));
                    self.evak_tempat(&fp, t);
                }
            }
            JrgType::Dict(v) => {
                self.ensure_extern("declare void @jrg_evak_dict(ptr, i64)", "jrg_evak_dict");
                let uk = self.ukuran_pasangan(v);
                self.emit(format!("call void @jrg_evak_dict(ptr {}, i64 {})", tempat, uk));
                if self.perlu_jelajah(v) {
                    let (pp, lp) = (self.fresh("evdp."), self.fresh("evdl."));
                    self.emit(format!("{} = getelementptr {{ ptr, i64 }}, ptr {}, i32 0, i32 0", pp, tempat));
                    self.emit(format!("{} = getelementptr {{ ptr, i64 }}, ptr {}, i32 0, i32 1", lp, tempat));
                    let (p, n) = (self.fresh("evdpv."), self.fresh("evdnv."));
                    self.emit(format!("{} = load ptr, ptr {}", p, pp));
                    self.emit(format!("{} = load i64, ptr {}", n, lp));
                    let v = (**v).clone();
                    self.evak_nilai_dict(&p, &n, &v);
                }
            }
            JrgType::Enum(nama) => {
                let Some(layout) = self.types.enums.get(nama).cloned() else { return };
                let perlu: Vec<_> = layout.variants.iter()
                    .filter(|x| x.payload.field_types().iter().any(|t| self.perlu_jelajah(t))).cloned().collect();
                if perlu.is_empty() { return; }
                let tp = self.fresh("evet.");
                self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 0", tp, ty.llvm_ty(), tempat));
                let tag = self.fresh("evetv.");
                self.emit(format!("{} = load i32, ptr {}", tag, tp));
                let usai = self.fresh_label("eve.usai.");
                let label: Vec<String> = perlu.iter().map(|_| self.fresh_label("eve.var.")).collect();
                let kasus: Vec<String> = perlu.iter().zip(&label).map(|(x, l)| format!("i32 {}, label %{}", x.tag, l)).collect();
                self.terminate(format!("switch i32 {}, label %{} [ {} ]", tag, usai, kasus.join(" ")));
                for (x, l) in perlu.iter().zip(&label) {
                    self.start_block(l.clone());
                    let ps = x.payload.as_llvm_struct();
                    let blob = self.fresh("eveb.");
                    self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 1", blob, ty.llvm_ty(), tempat));
                    for (i, t) in x.payload.field_types().iter().enumerate() {
                        if !self.perlu_jelajah(t) { continue; }
                        let fp = self.fresh("evef.");
                        self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 {}", fp, ps, blob, i));
                        self.evak_tempat(&fp, t);
                    }
                    if !self.is_terminated() { self.terminate(format!("br label %{}", usai)); }
                }
                self.start_block(usai);
            }
            // Tipe rekursif: isi kotak lewat `@evak.kotak.N` yang DITUNDA ke daftar kerja C, bukan dipanggil — rantai
            // panjang tidak menghabiskan stack (`jrg_evak_tunda`, dikuras sesudah tiap fase).
            JrgType::Kotak(isi) => {
                let k = isi.mangle_frag();
                let no = match self.evak_kotak.iter().position(|t| t.mangle_frag() == k) {
                    Some(i) => i,
                    None => { self.evak_kotak.push((**isi).clone()); self.evak_kotak.len() - 1 }
                };
                self.ensure_extern("declare void @jrg_evak_tunda(ptr, ptr)", "jrg_evak_tunda");
                self.emit(format!("call void @jrg_evak_tunda(ptr @evak.kotak.{}, ptr {})", no + 1, tempat));
            }
            JrgType::Struct(nama) => {
                let Some(layout) = self.types.structs.get(nama).cloned() else { return };
                for (i, f) in layout.fields.iter().enumerate() {
                    if !self.perlu_jelajah(&f.1) { continue; }
                    let fp = self.fresh("evsp.");
                    self.emit(format!("{} = getelementptr {}, ptr {}, i32 0, i32 {}", fp, ty.llvm_ty(), tempat, i));
                    self.evak_tempat(&fp, &f.1);
                }
            }
            _ => {}
        }
    }

    /// Slice pembawa bertingkat atas yang punya slot kapasitas: disalin dengan ruang lebih, slot kapasitasnya diisi.
    fn evak_slice_kap(&mut self, tempat: &str, e: &JrgType, kap: &str) {
        let (pp, lp) = (self.fresh("evpp."), self.fresh("evlp."));
        self.emit(format!("{} = getelementptr {{ ptr, i64 }}, ptr {}, i32 0, i32 0", pp, tempat));
        self.emit(format!("{} = getelementptr {{ ptr, i64 }}, ptr {}, i32 0, i32 1", lp, tempat));
        let (p, n) = (self.fresh("evpv."), self.fresh("evnv."));
        self.emit(format!("{} = load ptr, ptr {}", p, pp));
        self.emit(format!("{} = load i64, ptr {}", n, lp));
        let (g, uk) = (self.fresh("evg."), self.fresh("evuk."));
        self.emit(format!("{} = getelementptr {}, ptr null, i64 1", g, e.llvm_ty()));
        self.emit(format!("{} = ptrtoint ptr {} to i64", uk, g));
        let baru = self.fresh("evbaru.");
        self.emit(format!("{} = call ptr @jrg_evak_salin_kap(ptr {}, i64 {}, i64 {}, ptr {})", baru, p, n, uk, kap));
        self.emit(format!("store ptr {}, ptr {}", baru, pp));
        if self.perlu_jelajah(e) { let e = e.clone(); self.evak_tiap(&baru, &n, &e); }
    }

    /// Nilai bertipe ini memuat penyangga (teks atau slice) di kedalaman mana pun?
    fn perlu_jelajah(&self, t: &JrgType) -> bool {
        match t {
            JrgType::Str | JrgType::Slice(_) | JrgType::Fn(..) | JrgType::Any | JrgType::Kotak(_) => true,
            JrgType::Array(e, n) => *n > 0 && self.perlu_jelajah(e),
            JrgType::Tuple(ts) => ts.iter().any(|x| self.perlu_jelajah(x)),
            JrgType::Struct(n) => self.types.structs.get(n).is_some_and(|l| l.fields.iter().any(|f| self.perlu_jelajah(&f.1))),
            JrgType::Dict(_) => true,
            JrgType::Enum(n) => self.types.enums.get(n).is_some_and(|l| l.variants.iter()
                .any(|x| x.payload.field_types().iter().any(|t| self.perlu_jelajah(t)))),
            _ => false,
        }
    }

    /// Nilai tiap pasangan dict (`{ kunci, nilai }`) dijelajahi; kuncinya sudah dipindah `jrg_evak_dict`.
    fn evak_nilai_dict(&mut self, ptr: &str, n: &str, v: &JrgType) {
        let pty = self.tipe_pasangan(v);
        let i = self.alloca_raw("evdi.", "i64", Some(8));
        self.emit(format!("store i64 0, ptr {}", i));
        let (cek, badan, usai) = (self.fresh_label("evd.cek."), self.fresh_label("evd.badan."), self.fresh_label("evd.usai."));
        self.terminate(format!("br label %{}", cek));
        self.start_block(cek.clone());
        let iv = self.fresh("evdiv.");
        self.emit(format!("{} = load i64, ptr {}", iv, i));
        let c = self.fresh("evdc.");
        self.emit(format!("{} = icmp slt i64 {}, {}", c, iv, n));
        self.terminate(format!("br i1 {}, label %{}, label %{}", c, badan, usai));
        self.start_block(badan);
        let ep = self.fresh("evde.");
        self.emit(format!("{} = getelementptr {}, ptr {}, i64 {}, i32 1", ep, pty, ptr, iv));
        self.evak_tempat(&ep, v);
        let inc = self.fresh("evdn.");
        self.emit(format!("{} = add i64 {}, 1", inc, iv));
        self.emit(format!("store i64 {}, ptr {}", inc, i));
        self.terminate(format!("br label %{}", cek));
        self.start_block(usai);
    }

    /// `evak_tempat` atas `n` elemen bertipe `e` mulai di `ptr`.
    fn evak_tiap(&mut self, ptr: &str, n: &str, e: &JrgType) {
        let i = self.alloca_raw("evi.", "i64", Some(8));
        self.emit(format!("store i64 0, ptr {}", i));
        let (cek, badan, usai) = (self.fresh_label("evk.cek."), self.fresh_label("evk.badan."), self.fresh_label("evk.usai."));
        self.terminate(format!("br label %{}", cek));
        self.start_block(cek.clone());
        let iv = self.fresh("evki.");
        self.emit(format!("{} = load i64, ptr {}", iv, i));
        let c = self.fresh("evkc.");
        self.emit(format!("{} = icmp slt i64 {}, {}", c, iv, n));
        self.terminate(format!("br i1 {}, label %{}, label %{}", c, badan, usai));
        self.start_block(badan);
        let ep = self.fresh("evke.");
        self.emit(format!("{} = getelementptr {}, ptr {}, i64 {}", ep, e.llvm_ty(), ptr, iv));
        self.evak_tempat(&ep, e);
        let inc = self.fresh("evkn.");
        self.emit(format!("{} = add i64 {}, 1", inc, iv));
        self.emit(format!("store i64 {}, ptr {}", inc, i));
        self.terminate(format!("br label %{}", cek));
        self.start_block(usai);
    }

    /// Badan `@evak.buram.N(ptr slot)`: kotak tipe buram ke-N disalin kalau lahir sesudah titik, lalu isinya dijelajahi.
    /// Tipe yang tidak bisa disalin (channel, tugas, `Atomic`, `Kotak`) cuma diperiksa: baru = evakuasi batal.
    pub(crate) fn pancarkan_evak_buram(&mut self, no: usize) {
        let t = self.tipe_buram[no].clone();
        self.mulai_fungsi_kosong(JrgType::Unit);
        self.ensure_extern("declare ptr @jrg_evak_salin(ptr, i64)", "jrg_evak_salin");
        self.ensure_extern("declare void @jrg_evak_cek(ptr)", "jrg_evak_cek");
        let lama = self.fresh("ebl.");
        self.emit(format!("{} = load ptr, ptr %s", lama));
        if self.evakuabel(&t) {
            let (g, uk) = (self.fresh("ebg."), self.fresh("ebu."));
            self.emit(format!("{} = getelementptr {}, ptr null, i64 1", g, t.llvm_ty()));
            self.emit(format!("{} = ptrtoint ptr {} to i64", uk, g));
            let baru = self.fresh("ebb.");
            self.emit(format!("{} = call ptr @jrg_evak_salin(ptr {}, i64 {})", baru, lama, uk));
            self.emit(format!("store ptr {}, ptr %s", baru));
            if self.perlu_jelajah(&t) { self.evak_tempat(&baru, &t); }
        } else {
            self.emit(format!("call void @jrg_evak_cek(ptr {})", lama));
        }
        self.terminate("ret void".to_string());
        let badan = self.take_function_body();
        self.tambah_definisi(format!("define internal void @evak.buram.{}(ptr %s) nounwind {{\n{}}}\n", no + 1, badan));
        self.selesai_fungsi_kosong();
    }

    /// Kuras daftar kerja `Kotak` di akhir sebuah fase evakuasi. Selalu: isi tipe buram yang memuat `Kotak` baru
    /// diketahui sesudah loop ini dipancarkan, dan evakuasi jarang (ambang 1 MiB).
    fn kuras_evak_kotak(&mut self) {
        self.ensure_extern("declare void @jrg_evak_kuras()", "jrg_evak_kuras");
        self.emit("call void @jrg_evak_kuras()".to_string());
    }

    /// Badan `@evak.kotak.N(ptr slot)`: isi kotak disalin kalau lahir sesudah titik, lalu dijelajahi; kotak di dalamnya
    /// ditunda lagi, jadi kedalaman rantai tidak memakan stack.
    pub(crate) fn pancarkan_evak_kotak(&mut self, no: usize) {
        let t = self.evak_kotak[no].clone();
        self.mulai_fungsi_kosong(JrgType::Unit);
        self.ensure_extern("declare ptr @jrg_evak_salin(ptr, i64)", "jrg_evak_salin");
        let lama = self.fresh("ekl.");
        self.emit(format!("{} = load ptr, ptr %s", lama));
        let (g, uk) = (self.fresh("ekg."), self.fresh("eku."));
        self.emit(format!("{} = getelementptr {}, ptr null, i64 1", g, t.llvm_ty()));
        self.emit(format!("{} = ptrtoint ptr {} to i64", uk, g));
        let baru = self.fresh("ekb.");
        self.emit(format!("{} = call ptr @jrg_evak_salin(ptr {}, i64 {})", baru, lama, uk));
        self.emit(format!("store ptr {}, ptr %s", baru));
        if self.perlu_jelajah(&t) { self.evak_tempat(&baru, &t); }
        self.terminate("ret void".to_string());
        let badan = self.take_function_body();
        self.tambah_definisi(format!("define internal void @evak.kotak.{}(ptr %s) nounwind {{\n{}}}\n", no + 1, badan));
        self.selesai_fungsi_kosong();
    }

    /// `@jrg_evak_buram(kata, slot)`: pemilih penjelajah per nomor tipe buram; yang tak dikenal cuma diperiksa.
    pub(crate) fn definisi_evak_buram(&self) -> String {
        let tag = super::codegen_any::TAG_BURAM;
        let mut kepala = String::from("define internal void @jrg_evak_buram(i32 %w, ptr %s) {\nentry:\n  switch i32 %w, label %lain [");
        let mut badan = String::new();
        for i in 0..self.evak_terpancar {
            kepala.push_str(&format!(" i32 {}, label %b{}", tag | ((i as i32 + 1) << 8), i + 1));
            badan.push_str(&format!("b{0}:\n  call void @evak.buram.{0}(ptr %s)\n  ret void\n", i + 1));
        }
        format!("{} ]\n{}lain:\n  %p = load ptr, ptr %s\n  call void @jrg_evak_cek(ptr %p)\n  ret void\n}}\n", kepala, badan)
    }
}

/// R-arena: jalur cepat alokasi arena di IR, cerminan `BumpAllocator::alloc` (`runtime/src/lib.rs`) — `jrg_blok_malloc`
/// nol, `mulai = kursor` dijajarkan, muat sampai `ujung`: kursor maju dan `terakhir = mulai`. Selain itu (ukuran ≤ 0,
/// chunk penuh, blok `malloc`, arena belum ada) lewat `jrg_alloc`. `jrg_arena` dibaca tiap panggilan (evakuasi menukarnya).
pub(crate) const DEFINISI_ALOK: &str = "
define internal ptr @jrg.alok(i64 %n, i64 %a) alwaysinline nounwind {
masuk:
  %blok = load i32, ptr @jrg_blok_malloc
  %pos = icmp sgt i64 %n, 0
  %apos = icmp sgt i64 %a, 0
  %bebas = icmp eq i32 %blok, 0
  %b1 = and i1 %pos, %apos
  %boleh = and i1 %b1, %bebas
  br i1 %boleh, label %coba, label %lambat, !prof !1
coba:
  %k = load i64, ptr @jrg_arena
  %pu = getelementptr [4 x i64], ptr @jrg_arena, i64 0, i64 1
  %u = load i64, ptr %pu
  %a1 = add i64 %a, -1
  %ka = add i64 %k, %a1
  %na = xor i64 %a1, -1
  %m = and i64 %ka, %na
  %sisa = sub i64 %u, %m
  %didalam = icmp ule i64 %m, %u
  %cukup = icmp ule i64 %n, %sisa
  %ok = and i1 %didalam, %cukup
  br i1 %ok, label %cepat, label %lambat, !prof !1
cepat:
  %akhir = add i64 %m, %n
  store i64 %akhir, ptr @jrg_arena
  %pt = getelementptr [4 x i64], ptr @jrg_arena, i64 0, i64 2
  store i64 %m, ptr %pt
  %p = inttoptr i64 %m to ptr
  ret ptr %p
lambat:
  %q = call ptr @jrg_alloc(i64 %n, i64 %a)
  ret ptr %q
}
";

/// Jalur umum `jrg_arena_pulih_ke` di IR: chunk sama, tanpa titipan/peta indeks, `jrg_pulih_cepat` = 1 (tanpa racun,
/// cadangan belum dipakai) — kursor mundur, generasi naik, memo teks dan kursor `char_at` dibatalkan. Selain itu runtime.
const DEFINISI_PULIH: &str = "define internal void @jrg.pulih(i64 %k, i64 %c) noinline nounwind {
entry:
  %f = load i8, ptr @jrg_pulih_cepat
  %boleh = icmp eq i8 %f, 1
  br i1 %boleh, label %cek, label %lambat
cek:
  %pc = getelementptr [4 x i64], ptr @jrg_arena, i64 0, i64 3
  %ac = load i64, ptr %pc
  %sama = icmp eq i64 %ac, %c
  %tn = load i64, ptr @jrg_titipan_n
  %in = load i64, ptr @jrg_indeks_n
  %ti = or i64 %tn, %in
  %kosong = icmp eq i64 %ti, 0
  %cepat = and i1 %sama, %kosong
  br i1 %cepat, label %pulih, label %lambat
pulih:
  store i64 %k, ptr @jrg_arena
  %pt = getelementptr [4 x i64], ptr @jrg_arena, i64 0, i64 2
  store i64 %k, ptr %pt
  %g = load i64, ptr @jrg_arena_gen
  %g1 = add i64 %g, 1
  store i64 %g1, ptr @jrg_arena_gen
  store ptr null, ptr @jrg_teks_memo_p
  store i64 0, ptr @jrg_teks_memo_l
  store ptr null, ptr @jrg_char_cursor
  ret void
lambat:
  call void @jrg_arena_pulih_ke(i64 %k, i64 %c)
  ret void
}
";
