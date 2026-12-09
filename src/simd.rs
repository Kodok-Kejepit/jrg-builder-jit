// src/simd.rs — vektor SIMD (rencana pecahan P3, sakelar `JRG_SIMD=1`): SATU definisi lajur untuk interpreter dan VM.
// Nilai biasa tanpa alias: `Value::Vektor` memegang `Arc<Lajur>` (tulis lajur lewat `Arc::make_mut`), `VmValue::Vektor`
// `Arc<Mutex<Lajur>>` seperti tuple — jalur tulis VM mengubah di tempat sesudah `pisahkan` (keputusan 2026-12-10). Aturan tiap lajur = aturan skalar (bulat tepat di lebarnya, `f32` dibulatkan ke terdekat).

use std::fmt;

/// Sakelar P3: vektor ada kalau `JRG_SIMD=1` (sekali per proses), satu fungsi untuk tiga mesin.
pub fn simd_sungguhan() -> bool {
    static S: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("JRG_SIMD").is_ok_and(|v| v == "1"))
}

/// Jenis isi lajur.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Isi { Pecahan, Bulat, TakBertanda, Penanda }

/// Jenis vektor: isi lajur, lebar lajur (bit) dan jumlah lajur. 128 dan 256 bit saja.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Jenis { pub isi: Isi, pub lebar: u8, pub n: u8 }

/// Semua jenis yang bisa ditulis, urut nama.
pub const SEMUA: &[(&str, Jenis)] = &[
    ("f32x4", Jenis { isi: Isi::Pecahan, lebar: 32, n: 4 }), ("f32x8", Jenis { isi: Isi::Pecahan, lebar: 32, n: 8 }),
    ("f64x2", Jenis { isi: Isi::Pecahan, lebar: 64, n: 2 }), ("f64x4", Jenis { isi: Isi::Pecahan, lebar: 64, n: 4 }),
    ("i8x16", Jenis { isi: Isi::Bulat, lebar: 8, n: 16 }), ("i16x8", Jenis { isi: Isi::Bulat, lebar: 16, n: 8 }),
    ("i32x4", Jenis { isi: Isi::Bulat, lebar: 32, n: 4 }), ("i32x8", Jenis { isi: Isi::Bulat, lebar: 32, n: 8 }),
    ("i64x2", Jenis { isi: Isi::Bulat, lebar: 64, n: 2 }), ("i64x4", Jenis { isi: Isi::Bulat, lebar: 64, n: 4 }),
    ("u8x16", Jenis { isi: Isi::TakBertanda, lebar: 8, n: 16 }), ("u16x8", Jenis { isi: Isi::TakBertanda, lebar: 16, n: 8 }),
    ("u32x4", Jenis { isi: Isi::TakBertanda, lebar: 32, n: 4 }), ("u32x8", Jenis { isi: Isi::TakBertanda, lebar: 32, n: 8 }),
    ("u64x2", Jenis { isi: Isi::TakBertanda, lebar: 64, n: 2 }),
    ("m8x16", Jenis { isi: Isi::Penanda, lebar: 8, n: 16 }), ("m16x8", Jenis { isi: Isi::Penanda, lebar: 16, n: 8 }),
    ("m32x4", Jenis { isi: Isi::Penanda, lebar: 32, n: 4 }), ("m32x8", Jenis { isi: Isi::Penanda, lebar: 32, n: 8 }),
    ("m64x2", Jenis { isi: Isi::Penanda, lebar: 64, n: 2 }), ("m64x4", Jenis { isi: Isi::Penanda, lebar: 64, n: 4 }),
];

impl Jenis {
    pub fn dari_nama(nama: &str) -> Option<Jenis> { SEMUA.iter().find(|(n, _)| *n == nama).map(|(_, j)| *j) }
    pub fn nama(&self) -> &'static str { SEMUA.iter().find(|(_, j)| j == self).map(|(n, _)| *n).unwrap_or("vektor") }
    fn bita(&self) -> usize { self.lebar as usize / 8 }
}

/// Satu nilai lajur, dalam bentuk skalar bahasa.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Skalar { F32(f32), F64(f64), Bulat(i128), Bool(bool) }

/// Isi vektor: jenisnya dan 32 bita lajur (little-endian, yang tak terpakai nol).
#[derive(Clone, Debug, PartialEq)]
pub struct Lajur { pub jenis: Jenis, pub bita: [u8; 32] }

impl Lajur {
    pub fn nol(jenis: Jenis) -> Lajur { Lajur { jenis, bita: [0; 32] } }

    pub fn baca(&self, i: usize) -> Skalar {
        let b = self.jenis.bita();
        let p = &self.bita[i * b..i * b + b];
        let mut x = [0u8; 8];
        x[..b].copy_from_slice(p);
        let u = u64::from_le_bytes(x);
        match self.jenis.isi {
            Isi::Pecahan if b == 4 => Skalar::F32(f32::from_bits(u as u32)),
            Isi::Pecahan => Skalar::F64(f64::from_bits(u)),
            Isi::Penanda => Skalar::Bool(u != 0),
            Isi::TakBertanda => Skalar::Bulat(u as i128),
            // Bertanda: perpanjang tanda dari lebarnya.
            Isi::Bulat => { let geser = 64 - self.jenis.lebar as u32; Skalar::Bulat((((u << geser) as i64) >> geser) as i128) }
        }
    }

    /// Tulis lajur `i`; nilai harus sudah lolos `ke_lajur`.
    fn tulis_bits(&mut self, i: usize, u: u64) {
        let b = self.jenis.bita();
        self.bita[i * b..i * b + b].copy_from_slice(&u.to_le_bytes()[..b]);
    }

    /// Tulis `s` ke lajur `i` dengan aturan skalar: bulat harus muat TEPAT di lebar lajur (tidak dipotong diam-diam),
    /// pecahan ke lajur `f32` dibulatkan ke terdekat, bulat ke lajur pecahan harus terwakili tepat.
    pub fn tulis(&mut self, i: usize, s: Skalar) -> Result<(), String> {
        let j = self.jenis;
        let salah = |apa: &str| Err(pesan_lajur_salah(j.nama(), i, apa));
        let u = match (j.isi, s) {
            (Isi::Pecahan, Skalar::F64(f)) if j.lebar == 64 => f.to_bits(),
            (Isi::Pecahan, Skalar::F32(f)) if j.lebar == 64 => (f as f64).to_bits(),
            (Isi::Pecahan, Skalar::F64(f)) => (f as f32).to_bits() as u64,
            (Isi::Pecahan, Skalar::F32(f)) => f.to_bits() as u64,
            (Isi::Pecahan, Skalar::Bulat(n)) if j.lebar == 64 => {
                let f = n as f64;
                if f as i128 != n { return salah(&apa_tak_tepat(n)); }
                f.to_bits()
            }
            (Isi::Pecahan, Skalar::Bulat(n)) => {
                let f = n as f32;
                if f as i128 != n { return salah(&apa_tak_tepat(n)); }
                f.to_bits() as u64
            }
            (Isi::Bulat, Skalar::Bulat(n)) => {
                let (lo, hi) = (-(1i128 << (j.lebar - 1)), (1i128 << (j.lebar - 1)) - 1);
                if n < lo || n > hi { return salah(&apa_di_luar(j, n)); }
                n as i64 as u64
            }
            (Isi::TakBertanda, Skalar::Bulat(n)) => {
                let hi = if j.lebar == 64 { u64::MAX as i128 } else { (1i128 << j.lebar) - 1 };
                if n < 0 || n > hi { return salah(&apa_di_luar(j, n)); }
                n as u64
            }
            (Isi::Penanda, Skalar::Bool(b)) => if b { u64::MAX } else { 0 },
            (_, Skalar::F32(_) | Skalar::F64(_)) => return salah(APA_PECAHAN),
            (_, Skalar::Bool(_)) => return salah(APA_BOOL),
            (Isi::Penanda, Skalar::Bulat(_)) => return salah(APA_BILANGAN),
        };
        self.tulis_bits(i, u);
        Ok(())
    }

    /// `==` atas vektor: jenis sama DAN tiap lajur sama (NaN di lajur mana pun = tidak sama, `-0.0 == 0.0`).
    pub fn sama(&self, lain: &Lajur) -> bool {
        self.jenis == lain.jenis && (0..self.jenis.n as usize).all(|i| match (self.baca(i), lain.baca(i)) {
            (Skalar::F32(a), Skalar::F32(b)) => a == b,
            (Skalar::F64(a), Skalar::F64(b)) => a == b,
            (a, b) => a == b,
        })
    }
}

impl fmt::Display for Lajur {
    /// `f32x4(1.0, 2.0, 3.0, 4.0)`: tiap lajur dengan penampil skalarnya.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}(", self.jenis.nama())?;
        for i in 0..self.jenis.n as usize {
            if i > 0 { f.write_str(", ")?; }
            match self.baca(i) {
                Skalar::F32(x) => f.write_str(&crate::json_inti::tampil_f32(x))?,
                Skalar::F64(x) => write!(f, "{}", crate::interpreter::Value::Float(x))?,
                Skalar::Bulat(n) => write!(f, "{}", n)?,
                Skalar::Bool(b) => write!(f, "{}", b)?,
            }
        }
        f.write_str(")")
    }
}

/// Kalimat nilai yang tidak bisa masuk lajur — satu tempat untuk dua mesin.
pub fn pesan_lajur_salah(jenis: &str, i: impl fmt::Display, apa: &str) -> String {
    format!("lajur ke-{} `{}` tidak bisa berisi {}", i, jenis, apa)
}

/// Bagian `apa` kalimat `pesan_lajur_salah` — juga dipakai LLVM (nilainya diganti penanda yang diisi saat jalan).
pub fn apa_tak_tepat(n: impl fmt::Display) -> String { format!("bilangan bulat `{}` (tidak terwakili tepat)", n) }
pub fn apa_di_luar(j: Jenis, n: impl fmt::Display) -> String {
    format!("`{}` (di luar `{}{}`)", n, if j.isi == Isi::TakBertanda { "u" } else { "i" }, j.lebar)
}
pub const APA_PECAHAN: &str = "pecahan (tulis `x as int` kalau memang mau dipotong)";
pub const APA_BOOL: &str = "`bool`";
pub const APA_BILANGAN: &str = "bilangan (lajur penanda berisi `bool`)";

/// Kalimat indeks lajur di luar jangkauan (aturan indeks bahasa: negatif dari belakang).
pub fn pesan_indeks_lajur(jenis: &str, n: usize, i: impl fmt::Display) -> String {
    format!("index [{}] di luar batas — `{}` punya {} lajur (index valid: 0..{}, atau -1..-{} dari belakang)",
        i, jenis, n, n - 1, n)
}

/// Indeks lajur dengan aturan indeks bahasa.
pub fn indeks(jenis: Jenis, i: i128) -> Result<usize, String> {
    let n = jenis.n as i128;
    let k = if i < 0 { i + n } else { i };
    if k < 0 || k >= n { Err(pesan_indeks_lajur(jenis.nama(), n as usize, i)) } else { Ok(k as usize) }
}

// ── P3b: aritmetika lajur pecahan dan reduksi — satu definisi untuk dua mesin ────────────────────────────────

/// Operator lajur.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op { Tambah, Kurang, Kali, Bagi }

impl Op {
    fn simbol(self) -> &'static str { match self { Op::Tambah => "+", Op::Kurang => "-", Op::Kali => "*", Op::Bagi => "/" } }
}

/// Satu sisi operasi: vektor, atau skalar yang di-splat ke jenis vektor lawannya.
pub enum Operand<'a> { Vek(&'a Lajur), Skalar(Skalar) }

fn pecahan(s: Skalar) -> f64 {
    match s { Skalar::F32(f) => f as f64, Skalar::F64(f) => f, Skalar::Bulat(n) => n as f64, Skalar::Bool(b) => b as u8 as f64 }
}

/// Hasil lajur pecahan dibulatkan ke lebar lajurnya (aturan A: `f32` dihitung lewat `f64` tepat lalu dibulatkan).
fn ke_lajur(jenis: Jenis, x: f64) -> Skalar { if jenis.lebar == 32 { Skalar::F32(x as f32) } else { Skalar::F64(x) } }

fn wajib_pecahan(jenis: Jenis, apa: &str) -> Result<(), String> {
    if jenis.isi == Isi::Pecahan { return Ok(()); }
    Err(format!("{} atas `{}`: aritmetika lajur bulat dan penanda belum ada (rencana P3c)", apa, jenis.nama()))
}

/// Operand sebagai vektor berjenis `jenis` (skalar di-splat dengan aturan lajur).
fn sebagai_vektor(o: &Operand, jenis: Jenis) -> Result<Lajur, String> {
    match o {
        Operand::Vek(l) => Ok((*l).clone()),
        Operand::Skalar(s) => { let mut l = Lajur::nol(jenis); for i in 0..jenis.n as usize { l.tulis(i, *s)?; } Ok(l) }
    }
}

/// `a op b` per lajur. Dua vektor harus sejenis; vektor dan skalar: skalarnya di-splat.
pub fn biner(op: Op, a: Operand, b: Operand) -> Result<Lajur, String> {
    let jenis = match (&a, &b) {
        (Operand::Vek(x), Operand::Vek(y)) if x.jenis != y.jenis => return Err(format!(
            "tidak bisa `{}` antara `{}` dan `{}` — dua vektor harus sejenis", op.simbol(), x.jenis.nama(), y.jenis.nama())),
        (Operand::Vek(x), _) | (_, Operand::Vek(x)) => x.jenis,
        _ => unreachable!("salah satu operand vektor"),
    };
    wajib_pecahan(jenis, &format!("`{}`", op.simbol()))?;
    let (x, y) = (sebagai_vektor(&a, jenis)?, sebagai_vektor(&b, jenis)?);
    let mut h = Lajur::nol(jenis);
    for i in 0..jenis.n as usize {
        let (p, q) = (pecahan(x.baca(i)), pecahan(y.baca(i)));
        let r = match op { Op::Tambah => p + q, Op::Kurang => p - q, Op::Kali => p * q, Op::Bagi => p / q };
        h.tulis(i, ke_lajur(jenis, r))?;
    }
    Ok(h)
}

/// `-v` per lajur.
pub fn negasi(v: &Lajur) -> Result<Lajur, String> {
    wajib_pecahan(v.jenis, "`-`")?;
    let mut h = Lajur::nol(v.jenis);
    for i in 0..v.jenis.n as usize { h.tulis(i, ke_lajur(v.jenis, -pecahan(v.baca(i))))?; }
    Ok(h)
}

/// `min`/`max` lajur = aturan `math::min`/`max` skalar acuan: `a < b ? a : b` (NaN di pembanding = ambil kanan).
fn kecil(a: f64, b: f64) -> f64 { if a < b { a } else { b } }
fn besar(a: f64, b: f64) -> f64 { if a > b { a } else { b } }

/// Reduksi separuh-lipat (rancangan P3): langkah k menggabung lajur `i` dengan `i + N/2^k`, tiap hasil dibulatkan ke
/// lebar lajur — urutan yang sama dengan `shufflevector` separuh atas di LLVM.
fn lipat(v: &Lajur, f: fn(f64, f64) -> f64) -> Skalar {
    let mut x: Vec<f64> = (0..v.jenis.n as usize).map(|i| pecahan(v.baca(i))).collect();
    let bulat = |z: f64| pecahan(ke_lajur(v.jenis, z));
    while x.len() > 1 {
        let h = x.len() / 2;
        x = (0..h).map(|i| bulat(f(x[i], x[i + h]))).collect();
    }
    ke_lajur(v.jenis, x[0])
}

/// Method vektor (`v.sum()`, `v.min(w)`, …): penerima `v`, argumen sisanya. `None` = bukan method vektor.
pub fn metode(nama: &str, v: &Lajur, arg: &[Operand]) -> Option<Result<MetodeHasil, String>> {
    let jumlah = |n: usize| if arg.len() == n { Ok(()) } else {
        Err(format!("method `{}` `{}` butuh {} argumen, dapat {}", nama, v.jenis.nama(), n, arg.len()))
    };
    let per_lajur = |f: &dyn Fn(f64) -> f64| -> Result<MetodeHasil, String> {
        let mut h = Lajur::nol(v.jenis);
        for i in 0..v.jenis.n as usize { h.tulis(i, ke_lajur(v.jenis, f(pecahan(v.baca(i)))))?; }
        Ok(MetodeHasil::Vektor(h))
    };
    let dua = |g: fn(f64, f64) -> f64| -> Result<MetodeHasil, String> {
        let w = sebagai_vektor(&arg[0], v.jenis)?;
        let mut h = Lajur::nol(v.jenis);
        for i in 0..v.jenis.n as usize { h.tulis(i, ke_lajur(v.jenis, g(pecahan(v.baca(i)), pecahan(w.baca(i)))))?; }
        Ok(MetodeHasil::Vektor(h))
    };
    let r = match nama {
        "sum" | "min_lane" | "max_lane" | "abs" | "sqrt" | "min" | "max" | "fma" => (|| {
            wajib_pecahan(v.jenis, &format!("`{}`", nama))?;
            match nama {
                "sum" => { jumlah(0)?; Ok(MetodeHasil::Skalar(lipat(v, |a, b| a + b))) }
                "min_lane" => { jumlah(0)?; Ok(MetodeHasil::Skalar(lipat(v, kecil))) }
                "max_lane" => { jumlah(0)?; Ok(MetodeHasil::Skalar(lipat(v, besar))) }
                "abs" => { jumlah(0)?; per_lajur(&f64::abs) }
                "sqrt" => { jumlah(0)?; per_lajur(&f64::sqrt) }
                "min" => { jumlah(1)?; dua(kecil) }
                "max" => { jumlah(1)?; dua(besar) }
                _ => {
                    // `v.fma(a, b)` = `v * a + b` dengan SATU pembulatan, di lebar lajurnya sendiri.
                    jumlah(2)?;
                    let (a, b) = (sebagai_vektor(&arg[0], v.jenis)?, sebagai_vektor(&arg[1], v.jenis)?);
                    let mut h = Lajur::nol(v.jenis);
                    for i in 0..v.jenis.n as usize {
                        let s = match (v.baca(i), a.baca(i), b.baca(i)) {
                            (Skalar::F32(x), Skalar::F32(y), Skalar::F32(z)) => Skalar::F32(x.mul_add(y, z)),
                            (x, y, z) => Skalar::F64(pecahan(x).mul_add(pecahan(y), pecahan(z))),
                        };
                        h.tulis(i, s)?;
                    }
                    Ok(MetodeHasil::Vektor(h))
                }
            }
        })(),
        _ => return None,
    };
    Some(r)
}

/// Hasil method vektor: vektor baru atau satu lajur (reduksi).
pub enum MetodeHasil { Vektor(Lajur), Skalar(Skalar) }

/// Nama method vektor yang ada (untuk pintu method dan pemeriksa `x.m` tanpa kurung).
pub const METODE: &[&str] = &["sum", "min_lane", "max_lane", "abs", "sqrt", "min", "max", "fma"];
