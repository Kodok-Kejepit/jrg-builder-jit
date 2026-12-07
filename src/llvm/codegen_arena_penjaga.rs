// src/llvm/codegen_arena_penjaga.rs — penjaga tingkat program untuk pemulihan arena (arena-rancangan E3, langkah 3):
// badan yang memanggil lewat NILAI fungsi tidak tahu siapa yang dipanggilnya, jadi tiap fungsi yang pernah jadi nilai
// dan tiap closure di program harus lolos aturan badan bersih, dan program tidak boleh punya goroutine/channel/tugas.

use std::collections::HashSet;
use std::sync::OnceLock;

use crate::parser::*;

use super::codegen::Codegen;

/// Kunci memo penjaga di `fungsi_bersih_memo` (`\0` tidak bisa ditulis di nama JRG).
const KUNCI: &str = "\u{0}penjaga-program";

/// Namespace yang menyimpan nilai di luar putaran atau berbagi keadaan antar-korutin.
const RUANG_TERLARANG: &[&str] = &["future", "task", "Future", "Task", "ptr", "atomic", "mutex", "Atomic", "Mutex", "chan"];

fn bawaan() -> &'static HashSet<String> {
    static B: OnceLock<HashSet<String>> = OnceLock::new();
    B.get_or_init(|| crate::vm::daftar_builtin().into_iter().collect())
}

/// Nama bawaan (bukan fungsi milik program): panggilan atasnya tidak pernah lewat nilai fungsi.
pub(crate) fn nama_bawaan(n: &str) -> bool { bawaan().contains(n) }

/// Hasil pindaian satu badan.
#[derive(Default)]
struct Pindai {
    terlarang: bool,
    /// Nama telanjang di posisi NILAI (bukan yang dipanggil).
    nilai: Vec<String>,
    /// `ns::item` di posisi nilai.
    jalur: Vec<Vec<String>>,
    closure: Vec<(Vec<FnParam>, Expr)>,
    /// Nama yang diikat di badan ini (parameter, `let`/`var`, variabel `for`, pola): nilainya lokal, bukan bawaan.
    lokal: HashSet<String>,
}

impl Pindai {
    fn ikat(&mut self, p: &Pattern) {
        let mut n = Vec::new();
        crate::parser::kumpul_nama_pola(p, &mut n);
        self.lokal.extend(n);
    }

    fn blok(&mut self, b: &Block) {
        for s in &b.stmts { self.stmt(s); }
        if let Some(t) = &b.tail { self.expr(t, false); }
    }

    fn stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Let(l) => { self.ikat(&l.pattern); self.expr(&l.init, false) }
            Stmt::Var(v) => { self.lokal.insert(v.name.clone()); if let Some(x) = &v.init { self.expr(x, false); } }
            Stmt::Const(c) => self.expr(&c.value, false),
            Stmt::Expr(e) => self.expr(e, false),
            Stmt::Assign(a) => { for e in a.targets.iter().chain(&a.values) { self.expr(e, false); } }
            Stmt::ShortDecl(d) => { self.lokal.extend(d.names.iter().cloned()); for e in &d.values { self.expr(e, false); } }
            Stmt::If(i) => self.jika(i),
            Stmt::For(ForStmt::Classic { init, cond, post, body, .. }) => {
                if let Some(s) = init { self.stmt(s); }
                if let Some(c) = cond { self.expr(c, false); }
                if let Some(s) = post { self.stmt(s); }
                self.blok(body);
            }
            Stmt::For(ForStmt::Range { vars, iter, body, .. }) => {
                self.lokal.extend(vars.iter().cloned());
                self.expr(iter, false);
                self.blok(body);
            }
            Stmt::While(w) => { self.expr(&w.cond, false); self.blok(&w.body); }
            Stmt::Loop(l) => self.blok(&l.body),
            Stmt::Match(m) => { self.expr(&m.scrutinee, false); for a in &m.arms { self.lengan(a); } }
            Stmt::Return(r) => { for e in &r.values { self.expr(e, false); } }
            Stmt::Defer(d) => self.expr(&d.expr, false),
            Stmt::Block(b) => self.blok(b),
            // `fn` bersarang: badannya tidak ikut diperiksa di tempat lain, jadi nilainya tidak bisa dijamin.
            Stmt::Spawn(_) | Stmt::Select(_) | Stmt::Fn(_) | Stmt::Error(_) => self.terlarang = true,
            Stmt::Break(_) | Stmt::Continue(_) => {}
        }
    }

    fn jika(&mut self, i: &IfStmt) {
        if let Some(s) = &i.init { self.stmt(s); }
        self.expr(&i.cond, false);
        self.blok(&i.then);
        for (init, c, b) in &i.else_ifs {
            if let Some(s) = init { self.stmt(s); }
            self.expr(c, false);
            self.blok(b);
        }
        if let Some(b) = &i.else_ { self.blok(b); }
    }

    fn lengan(&mut self, a: &MatchArm) {
        for p in &a.patterns { self.ikat(p); }
        if let Some(g) = &a.guard { self.expr(g, false); }
        match &a.body {
            MatchBody::Expr(e) => self.expr(e, false),
            MatchBody::Block(b) => self.blok(b),
        }
    }

    fn expr(&mut self, e: &Expr, dipanggil: bool) {
        match e {
            Expr::Ident(n, _) => { if !dipanggil { self.nilai.push(n.clone()); } }
            Expr::PathExpr { segments, .. } => {
                let s = super::infer::tanpa_awalan_bawaan(segments);
                if s.first().is_some_and(|ns| RUANG_TERLARANG.contains(&ns.as_str())) { self.terlarang = true; }
                if !dipanggil { self.jalur.push(s.to_vec()); }
            }
            Expr::Literal(..) | Expr::Error(_) => {}
            Expr::Unary { expr, .. } | Expr::Cast { expr, .. } | Expr::Propagate { expr, .. } => self.expr(expr, false),
            Expr::Await { .. } | Expr::MakeChan { .. } | Expr::Send { .. } | Expr::Recv { .. } => self.terlarang = true,
            Expr::Binary { lhs, rhs, .. } => { self.expr(lhs, false); self.expr(rhs, false); }
            // `x |> f` memanggil `f`, tapi `f` di sana bisa nilai apa pun: dianggap nilai.
            Expr::Pipe { lhs, rhs, .. } => { self.expr(lhs, false); self.expr(rhs, false); }
            Expr::Ternary { cond, then, else_, .. } => { self.expr(cond, false); self.expr(then, false); self.expr(else_, false); }
            Expr::Field { obj, .. } => self.expr(obj, false),
            Expr::Method { obj, args, .. } => { self.expr(obj, false); for a in args { self.expr(a, false); } }
            Expr::Index { obj, idx, .. } => { self.expr(obj, false); self.expr(idx, false); }
            Expr::Slice { obj, lo, hi, .. } => {
                self.expr(obj, false);
                if let Some(x) = lo { self.expr(x, false); }
                if let Some(x) = hi { self.expr(x, false); }
            }
            Expr::Call { func, args, .. } => { self.expr(func, true); for a in args { self.expr(a, false); } }
            Expr::Closure { params, body, .. } => {
                for p in params { self.ikat(&p.pattern); }
                self.closure.push((params.clone(), (**body).clone()));
                for p in params { if let Some(d) = &p.default { self.expr(d, false); } }
                self.expr(body, false);
            }
            Expr::Block(b) => self.blok(b),
            Expr::Struct { fields, spread, .. } => {
                for f in fields { self.expr(&f.value, false); }
                if let Some(s) = spread { self.expr(s, false); }
            }
            Expr::Array { elems, .. } | Expr::Tuple { elems, .. } => { for x in elems { self.expr(x, false); } }
            Expr::ArrayRepeat { elem, count, .. } => { self.expr(elem, false); self.expr(count, false); }
            Expr::Range { lo, hi, .. } => {
                if let Some(x) = lo { self.expr(x, false); }
                if let Some(x) = hi { self.expr(x, false); }
            }
            Expr::Match { scrutinee, arms, .. } => { self.expr(scrutinee, false); for a in arms { self.lengan(a); } }
            Expr::If(i) => self.jika(i),
            Expr::Template { parts, .. } => {
                for p in parts { if let TemplatePart::Expr(x) = p { self.expr(x, false); } }
            }
        }
    }
}

/// Akar sasaran penugasan di badan closure, dan nama yang dideklarasikan di sana (cuma bentuk sederhana — yang
/// terlewat membuat closure ditolak, tidak pernah sebaliknya).
#[derive(Default)]
struct Tulisan { akar: HashSet<String>, deklarasi: HashSet<String> }

impl Tulisan {
    fn blok(&mut self, b: &Block) {
        for s in &b.stmts { self.stmt(s); }
        if let Some(t) = &b.tail { self.expr(t); }
    }

    fn stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Let(l) => {
                if let Some(n) = super::codegen::pattern_simple_name(&l.pattern) { self.deklarasi.insert(n); }
                self.expr(&l.init);
            }
            Stmt::Var(v) => { self.deklarasi.insert(v.name.clone()); if let Some(x) = &v.init { self.expr(x); } }
            Stmt::Const(c) => { self.deklarasi.insert(c.name.clone()); self.expr(&c.value); }
            Stmt::ShortDecl(d) => {
                for n in &d.names { self.deklarasi.insert(n.clone()); }
                for e in &d.values { self.expr(e); }
            }
            Stmt::Assign(a) => {
                for t in &a.targets {
                    let mut x = t;
                    loop {
                        match x {
                            Expr::Field { obj, .. } | Expr::Index { obj, .. } => x = obj,
                            Expr::Ident(n, _) => { self.akar.insert(n.clone()); break; }
                            _ => { self.akar.insert("\u{0}".into()); break; }
                        }
                    }
                }
                for e in a.targets.iter().chain(&a.values) { self.expr(e); }
            }
            Stmt::Expr(e) => self.expr(e),
            Stmt::If(i) => self.jika(i),
            Stmt::For(ForStmt::Classic { init, cond, post, body, .. }) => {
                if let Some(s) = init { self.stmt(s); }
                if let Some(c) = cond { self.expr(c); }
                if let Some(s) = post { self.stmt(s); }
                self.blok(body);
            }
            Stmt::For(ForStmt::Range { vars, iter, body, .. }) => {
                for v in vars { self.deklarasi.insert(v.clone()); }
                self.expr(iter);
                self.blok(body);
            }
            Stmt::While(w) => { self.expr(&w.cond); self.blok(&w.body); }
            Stmt::Loop(l) => self.blok(&l.body),
            Stmt::Match(m) => { self.expr(&m.scrutinee); for a in &m.arms { self.lengan(a); } }
            Stmt::Return(r) => { for e in &r.values { self.expr(e); } }
            Stmt::Defer(d) => self.expr(&d.expr),
            Stmt::Block(b) => self.blok(b),
            Stmt::Spawn(_) | Stmt::Select(_) | Stmt::Fn(_) | Stmt::Error(_) => { self.akar.insert("\u{0}".into()); }
            Stmt::Break(_) | Stmt::Continue(_) => {}
        }
    }

    fn jika(&mut self, i: &IfStmt) {
        if let Some(s) = &i.init { self.stmt(s); }
        self.expr(&i.cond);
        self.blok(&i.then);
        for (init, c, b) in &i.else_ifs {
            if let Some(s) = init { self.stmt(s); }
            self.expr(c);
            self.blok(b);
        }
        if let Some(b) = &i.else_ { self.blok(b); }
    }

    fn lengan(&mut self, a: &MatchArm) {
        if let Some(g) = &a.guard { self.expr(g); }
        match &a.body {
            MatchBody::Expr(e) => self.expr(e),
            MatchBody::Block(b) => self.blok(b),
        }
    }

    /// Cuma ekspresi yang memuat pernyataan (blok, `if`, `match`, closure bersarang) yang perlu ditelusuri.
    fn expr(&mut self, e: &Expr) {
        match e {
            Expr::Block(b) => self.blok(b),
            Expr::If(i) => self.jika(i),
            Expr::Match { scrutinee, arms, .. } => { self.expr(scrutinee); for a in arms { self.lengan(a); } }
            Expr::Closure { body, .. } => self.expr(body),
            Expr::Call { func, args, .. } => { self.expr(func); for a in args { self.expr(a); } }
            Expr::Method { obj, args, .. } => { self.expr(obj); for a in args { self.expr(a); } }
            Expr::Binary { lhs, rhs, .. } | Expr::Pipe { lhs, rhs, .. } => { self.expr(lhs); self.expr(rhs); }
            Expr::Unary { expr, .. } | Expr::Cast { expr, .. } | Expr::Propagate { expr, .. } => self.expr(expr),
            Expr::Ternary { cond, then, else_, .. } => { self.expr(cond); self.expr(then); self.expr(else_); }
            Expr::Array { elems, .. } | Expr::Tuple { elems, .. } => { for x in elems { self.expr(x); } }
            Expr::Struct { fields, spread, .. } => {
                for f in fields { self.expr(&f.value); }
                if let Some(s) = spread { self.expr(s); }
            }
            Expr::Field { obj, .. } => self.expr(obj),
            Expr::Index { obj, idx, .. } => { self.expr(obj); self.expr(idx); }
            _ => {}
        }
    }
}

impl Codegen {
    /// Jalankan `f` dengan `unit_kini` = `u`: nama di badan milik unit itu diselesaikan di tabel unitnya.
    pub(crate) fn dengan_unit<T>(&mut self, u: usize, f: impl FnOnce(&mut Self) -> T) -> T {
        let lama = self.unit_kini;
        self.unit_kini = u;
        let r = f(self);
        self.unit_kini = lama;
        r
    }

    /// Boleh memanggil lewat nilai fungsi di badan yang dipulihkan? Sekali per program.
    pub(crate) fn penjaga_program(&mut self) -> bool {
        if let Some(&b) = self.fungsi_bersih_memo.get(KUNCI) { return b; }
        // Dianggap benar selama dihitung (fungsi yang sedang diperiksa memanggil lewat nilai fungsi juga); kalau
        // akhirnya salah, memo fungsi yang mungkin bersandar padanya dibuang.
        self.fungsi_bersih_memo.insert(KUNCI.to_string(), true);
        let ok = self.hitung_penjaga();
        if !ok { self.fungsi_bersih_memo.clear(); }
        self.fungsi_bersih_memo.insert(KUNCI.to_string(), ok);
        ok
    }

    fn hitung_penjaga(&mut self) -> bool {
        // Method default trait tidak terlihat dari sini: program bertrait tidak dijaga.
        if !self.tables.traits.is_empty() { super::codegen_arena::catat_pulih(|| "penjaga: program bertrait".into()); return false; }
        let lapis = self.unit_lapis;
        let mut badan: Vec<(usize, Pindai)> = Vec::new();
        let fungsi: Vec<(String, std::rc::Rc<FnDecl>)> = self.tables.functions.iter().map(|(k, f)| (k.clone(), f.clone())).collect();
        for (k, f) in &fungsi {
            let u = super::modul::unit_dari(k);
            if Some(u) == lapis { continue; }
            badan.push((u, Self::pindai_fungsi(f)));
        }
        let metode: Vec<(String, std::rc::Rc<FnDecl>)> = self.tables.impls.iter()
            .flat_map(|(t, m)| m.values().map(move |f| (t.clone(), f.clone()))).collect();
        for (t, f) in &metode {
            let u = self.tables.unit_tipe.get(super::generik::dasar(t)).copied().unwrap_or(0);
            if Some(u) == lapis { continue; }
            badan.push((u, Self::pindai_fungsi(f)));
        }
        for (k, c) in &self.tables.consts {
            let mut p = Pindai::default();
            p.expr(&c.value, false);
            badan.push((super::modul::unit_dari(k), p));
        }
        for v in &self.tables.vars {
            let mut p = Pindai::default();
            if let Some(x) = &v.value { p.expr(x, false); }
            badan.push((super::modul::unit_dari(&v.name), p));
        }
        for (n, s) in &self.tables.structs {
            let mut p = Pindai::default();
            for f in &s.fields { if let Some(d) = &f.default { p.expr(d, false); } }
            badan.push((self.tables.unit_tipe.get(n.as_str()).copied().unwrap_or(0), p));
        }
        for (u, p) in badan {
            if Some(u) == lapis { continue; }
            if p.terlarang { super::codegen_arena::catat_pulih(|| format!("penjaga: konstruksi terlarang di unit {}", u)); return false; }
            let ok = self.dengan_unit(u, |cg| {
                p.nilai.iter().filter(|n| !p.lokal.contains(*n)).all(|n| { let b = cg.nilai_nama_aman(n); if !b { super::codegen_arena::catat_pulih(|| format!("penjaga: nilai `{}` (unit {})", n, u)); } b })
                    && p.jalur.iter().all(|j| { let b = cg.nilai_jalur_aman(j); if !b { super::codegen_arena::catat_pulih(|| format!("penjaga: jalur {:?} (unit {})", j, u)); } b })
                    && p.closure.iter().all(|(ps, b)| { let k = cg.closure_aman(ps, b); if !k { super::codegen_arena::catat_pulih(|| format!("penjaga: closure (unit {})", u)); } k })
            });
            if !ok { return false; }
        }
        true
    }

    fn pindai_fungsi(f: &FnDecl) -> Pindai {
        let mut p = Pindai::default();
        for x in &f.params { p.ikat(&x.pattern); if let Some(d) = &x.default { p.expr(d, false); } }
        match &*f.body {
            FnBody::Block(b) => p.blok(b),
            FnBody::Expr(e) => p.expr(e, false),
            FnBody::Abstrak => {}
        }
        p
    }

    /// Nama telanjang yang dipakai sebagai nilai: fungsi milik program harus bersih; bawaan sebagai nilai tidak dijaga.
    fn nilai_nama_aman(&mut self, n: &str) -> bool {
        if let Some(f) = self.tables.functions.get(&self.k(n)).cloned() { return self.fungsi_bersih(n, &f); }
        if matches!(n, "Some" | "Ok" | "Err" | "None" | "self" | "_") { return true; }
        // Lokal atau parameter bernama sama dengan bawaan ikut ditolak: perkiraan yang aman.
        !nama_bawaan(n)
    }

    fn nilai_jalur_aman(&mut self, j: &[String]) -> bool {
        // `alias::E::V`: varian enum milik modul.
        if let [alias, e, v] = j {
            return self.unit_alias(alias).is_some() && self.enum_punya_varian(v, false).iter().chain(self.enum_punya_varian(v, true).iter())
                .any(|n| crate::ruang_tipe::bersih(super::generik::dasar(n)) == e.as_str());
        }
        let [ns, item] = j else { return false };
        if let Some(u) = self.unit_alias(ns) {
            let kunci = super::modul::kunci(u, item);
            // Konstanta dan varian milik modul diperiksa di unitnya sendiri (initializer-nya ikut dipindai).
            return match self.tables.functions.get(&kunci).cloned() {
                Some(f) => self.dengan_unit(u, |cg| cg.fungsi_bersih(item, &f)),
                None => true,
            };
        }
        if self.tables.enums.contains_key(ns.as_str()) || matches!(ns.as_str(), "Option" | "Result") { return true; }
        // Konstanta bawaan (`math::PI`): bukan fungsi, cuma dibaca.
        if ns == "math" && item.chars().all(|c| c.is_ascii_uppercase() || c == '_' || c.is_ascii_digit()) { return true; }
        // `Tipe::metode` sebagai nilai: badannya diperiksa di unit tipenya. Selain itu bawaan sebagai nilai: tidak dijaga.
        if let Some(f) = self.tables.impls.get(ns.as_str()).and_then(|m| m.get(item.as_str())).cloned() {
            let u = self.tables.unit_tipe.get(super::generik::dasar(ns)).copied().unwrap_or(0);
            return self.dengan_unit(u, |cg| cg.fungsi_bersih(&format!("{}::{}", ns, item), &f));
        }
        false
    }

    /// Closure: tidak menulis nama di luar dirinya (tangkapan), dan badannya bersih.
    fn closure_aman(&mut self, params: &[FnParam], body: &Expr) -> bool {
        let mut t = Tulisan::default();
        for p in params { if let Some(n) = super::codegen::pattern_simple_name(&p.pattern) { t.deklarasi.insert(n); } }
        t.expr(body);
        if !t.akar.iter().all(|a| t.deklarasi.contains(a)) { return false; }
        self.expr_bersih(body)
    }
}
