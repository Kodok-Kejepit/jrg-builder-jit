// src/simd.rs — vektor SIMD (rencana pecahan P3, sakelar `JRG_SIMD=1`): SATU definisi lajur untuk interpreter dan VM.
// Nilai biasa tanpa alias: `Value::Vektor` memegang `Arc<Lajur>` (tulis lajur lewat `Arc::make_mut`), `VmValue::Vektor`
// `Arc<Mutex<Lajur>>` seperti tuple — jalur tulis VM mengubah di tempat sesudah `pisahkan` (keputusan 2026-12-10). Aturan tiap lajur = aturan skalar (bulat tepat di lebarnya, `f32` dibulatkan ke terdekat).

use std::fmt;

/// Sakelar P3: vektor ada (sekali per proses), satu fungsi untuk tiga mesin. NYALA sejak 2026-12-11; `JRG_SIMD=0`
/// mematikannya untuk mengukur (arti lama: `f32x4` dkk. nama biasa).
pub fn simd_sungguhan() -> bool {
    static S: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("JRG_SIMD").map_or(true, |v| v != "0"))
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
    pub(crate) fn tulis_bits(&mut self, i: usize, u: u64) {
        let b = self.jenis.bita();
        self.bita[i * b..i * b + b].copy_from_slice(&u.to_le_bytes()[..b]);
    }

    /// Tulis `s` ke lajur `i` dengan aturan skalar: bulat harus muat TEPAT di lebar lajur (tidak dipotong diam-diam),
    /// pecahan ke lajur `f32` dibulatkan ke terdekat, bulat ke lajur pecahan harus terwakili tepat.
    pub fn tulis(&mut self, i: usize, s: Skalar) -> Result<(), String> {
        let j = self.jenis;
        let u = ke_bits(j, s).map_err(|apa| pesan_lajur_salah(j.nama(), i, &apa))?;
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
    match jenis.isi {
        Isi::Pecahan => Ok(()),
        Isi::Penanda => Err(format!("{} atas `{}`: penanda bukan bilangan — ia cuma punya `& | ^`, `all`, `any` dan \
                                     `select`", apa, jenis.nama())),
        _ => Err(format!("{} atas `{}`: cuma untuk lajur pecahan", apa, jenis.nama())),
    }
}

/// Operand sebagai vektor berjenis `jenis` (skalar di-splat dengan aturan lajur).
fn sebagai_vektor(o: &Operand, jenis: Jenis) -> Result<Lajur, String> {
    match o {
        // Vektor lain jenis DITOLAK: membaca lajurnya dengan tata letak `jenis` adalah jawaban tanpa suara (temuan Yoga).
        Operand::Vek(l) if l.jenis != jenis => Err(format!(
            "vektor `{}` dan `{}` harus sejenis", jenis.nama(), l.jenis.nama())),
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
    if matches!(v.jenis.isi, Isi::Bulat | Isi::TakBertanda) {
        return per_lajur_bulat(v, |x| (x.checked_neg(), format!("-({})", x)));
    }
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
        "sum" | "min_lane" | "max_lane" | "abs" | "min" | "max" if matches!(v.jenis.isi, Isi::Bulat | Isi::TakBertanda) =>
            metode_bulat(nama, v, arg, &jumlah),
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

// ── P3c: lajur bulat berperiksa, operator bit, bandingan per lajur dan penanda ────────────────────────────

/// Operator lajur bulat (pecahan lewat `biner`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpBulat { Tambah, Kurang, Kali, Bagi, Sisa, Dan, Atau, Xor, GeserKiri, GeserKanan }

impl OpBulat {
    pub fn simbol(self) -> &'static str {
        match self {
            OpBulat::Tambah => "+", OpBulat::Kurang => "-", OpBulat::Kali => "*", OpBulat::Bagi => "/",
            OpBulat::Sisa => "%", OpBulat::Dan => "&", OpBulat::Atau => "|", OpBulat::Xor => "^",
            OpBulat::GeserKiri => "<<", OpBulat::GeserKanan => ">>",
        }
    }
}

/// Batas nilai lajur bulat bertanda/tak bertanda.
fn batas(j: Jenis) -> (i128, i128) {
    match j.isi {
        Isi::TakBertanda => (0, if j.lebar == 64 { u64::MAX as i128 } else { (1i128 << j.lebar) - 1 }),
        _ => (-(1i128 << (j.lebar - 1)), (1i128 << (j.lebar - 1)) - 1),
    }
}

fn bulat(s: Skalar) -> i128 { match s { Skalar::Bulat(n) => n, Skalar::Bool(b) => b as i128, Skalar::F32(f) => f as i128, Skalar::F64(f) => f as i128 } }

/// Kalimat luapan per lajur — satu tempat untuk dua mesin (pola `pesan_luber`).
pub fn pesan_luber_lajur(j: Jenis, i: impl fmt::Display, op: &str, x: impl fmt::Display, y: impl fmt::Display) -> String {
    let (lo, hi) = batas(j);
    format!("lajur ke-{} `{}`: hasil `{} {} {}` di luar {}..{} — pakai `wrap_add`/`wrap_sub`/`wrap_mul` kalau memang \
             mau membungkus", i, j.nama(), x, op, y, lo, hi)
}

/// Bagi/sisa dengan nol di lajur `i`.
pub fn pesan_nol_lajur(j: Jenis, i: impl fmt::Display, p: impl fmt::Display, op: OpBulat) -> String {
    format!("lajur ke-{} `{}`: `{} {} 0` — tidak bisa {} dengan nol", i, j.nama(), p, op.simbol(),
        if op == OpBulat::Bagi { "bagi" } else { "cari sisa bagi" })
}

/// Geseran di luar `0..lebar` di lajur `i`.
pub fn pesan_geser_lajur(j: Jenis, i: impl fmt::Display, q: impl fmt::Display) -> String {
    format!("lajur ke-{} `{}`: geser `{}` di luar 0..{}", i, j.nama(), q, j.lebar - 1)
}

/// `<<` yang membuang bit di lajur `i`.
pub fn pesan_buang_lajur(j: Jenis, i: impl fmt::Display, p: impl fmt::Display, q: impl fmt::Display) -> String {
    format!("lajur ke-{} `{}`: `{} << {}` membuang bit — tulis `wrap_mul` atau perkecil geserannya", i, j.nama(), p, q)
}

/// Operator bulat atas dua operand (vektor sejenis, atau vektor dan skalar di-splat). Luapan, bagi nol, geser di luar
/// lebar, dan `<<` yang membuang bit GAGAL keras menyebut lajurnya — tidak pernah membungkus diam-diam.
pub fn biner_bulat(op: OpBulat, a: Operand, b: Operand) -> Result<Lajur, String> {
    let jenis = match (&a, &b) {
        (Operand::Vek(x), Operand::Vek(y)) if x.jenis != y.jenis => return Err(format!(
            "tidak bisa `{}` antara `{}` dan `{}` — dua vektor harus sejenis", op.simbol(), x.jenis.nama(), y.jenis.nama())),
        (Operand::Vek(x), _) | (_, Operand::Vek(x)) => x.jenis,
        _ => unreachable!("salah satu operand vektor"),
    };
    if jenis.isi == Isi::Pecahan {
        return match op {
            OpBulat::Tambah => biner(Op::Tambah, a, b), OpBulat::Kurang => biner(Op::Kurang, a, b),
            OpBulat::Kali => biner(Op::Kali, a, b), OpBulat::Bagi => biner(Op::Bagi, a, b),
            _ => Err(format!("`{}` atas `{}`: cuma untuk lajur bulat", op.simbol(), jenis.nama())),
        };
    }
    let bit = matches!(op, OpBulat::Dan | OpBulat::Atau | OpBulat::Xor);
    if jenis.isi == Isi::Penanda && !bit {
        return Err(format!("`{}` atas `{}`: penanda cuma untuk `& | ^`, `select`, `all`, `any`", op.simbol(), jenis.nama()));
    }
    let (x, y) = (sebagai_vektor(&a, jenis)?, sebagai_vektor(&b, jenis)?);
    let (lo, hi) = batas(jenis);
    let mut h = Lajur::nol(jenis);
    for i in 0..jenis.n as usize {
        if jenis.isi == Isi::Penanda {
            let (p, q) = (x.baca(i) == Skalar::Bool(true), y.baca(i) == Skalar::Bool(true));
            let r = match op { OpBulat::Dan => p & q, OpBulat::Atau => p | q, _ => p ^ q };
            h.tulis(i, Skalar::Bool(r))?;
            continue;
        }
        let (p, q) = (bulat(x.baca(i)), bulat(y.baca(i)));
        let luber = || pesan_luber_lajur(jenis, i, op.simbol(), p, q);
        let r = match op {
            OpBulat::Tambah => p + q, OpBulat::Kurang => p - q, OpBulat::Kali => p * q,
            OpBulat::Bagi | OpBulat::Sisa if q == 0 => return Err(pesan_nol_lajur(jenis, i, p, op)),
            // Dibulatkan ke arah nol, sisa mengikuti tanda pembilang — aturan skalar.
            OpBulat::Bagi => p / q, OpBulat::Sisa => p % q,
            OpBulat::Dan => p & q, OpBulat::Atau => p | q, OpBulat::Xor => p ^ q,
            OpBulat::GeserKiri | OpBulat::GeserKanan => {
                if q < 0 || q >= jenis.lebar as i128 {
                    return Err(pesan_geser_lajur(jenis, i, q));
                }
                if op == OpBulat::GeserKanan { p >> q } else {
                    let r = p << q;
                    if r < lo || r > hi { return Err(pesan_buang_lajur(jenis, i, p, q)); }
                    r
                }
            }
        };
        if r < lo || r > hi { return Err(luber()); }
        h.tulis(i, Skalar::Bulat(r))?;
    }
    Ok(h)
}

/// `wrap_add`/`wrap_sub`/`wrap_mul` lajur bulat: modulo 2^lebar, yang memang sengaja membungkus.
fn bungkus(op: OpBulat, v: &Lajur, w: &Lajur) -> Lajur {
    let mut h = Lajur::nol(v.jenis);
    let lebar = v.jenis.lebar as u32;
    for i in 0..v.jenis.n as usize {
        let (p, q) = (bulat(v.baca(i)) as u128, bulat(w.baca(i)) as u128);
        let r = match op { OpBulat::Tambah => p.wrapping_add(q), OpBulat::Kurang => p.wrapping_sub(q), _ => p.wrapping_mul(q) };
        let m = if lebar == 128 { r } else { r & ((1u128 << lebar) - 1) };
        // Bit atas lebarnya dibuang; bertanda diperpanjang lagi dari lebarnya.
        let u = m as u64;
        h.tulis_bits(i, u);
    }
    h
}

/// Bandingan per lajur → penanda `m{lebar}x{n}`. Pecahan: IEEE (NaN palsu, kecuali `lanes_ne`).
fn banding(nama: &str, v: &Lajur, w: &Lajur) -> Result<Lajur, String> {
    let mj = SEMUA.iter().map(|(_, j)| *j)
        .find(|j| j.isi == Isi::Penanda && j.lebar == v.jenis.lebar && j.n == v.jenis.n)
        .ok_or_else(|| format!("`{}` atas `{}`: tidak ada jenis penanda selebar ini", nama, v.jenis.nama()))?;
    let mut h = Lajur::nol(mj);
    for i in 0..v.jenis.n as usize {
        let r = match (v.baca(i), w.baca(i)) {
            (Skalar::Bulat(p), Skalar::Bulat(q)) => match nama {
                "lanes_eq" => p == q, "lanes_ne" => p != q, "lanes_lt" => p < q,
                "lanes_le" => p <= q, "lanes_gt" => p > q, _ => p >= q,
            },
            (a, b) => { let (p, q) = (pecahan(a), pecahan(b)); match nama {
                "lanes_eq" => p == q, "lanes_ne" => p != q, "lanes_lt" => p < q,
                "lanes_le" => p <= q, "lanes_gt" => p > q, _ => p >= q,
            } }
        };
        h.tulis(i, Skalar::Bool(r))?;
    }
    Ok(h)
}

/// Method P3c (bulat dan penanda). `None` = bukan method ini.
pub fn metode_p3c(nama: &str, v: &Lajur, arg: &[Operand]) -> Option<Result<MetodeHasil, String>> {
    let jumlah = |n: usize| if arg.len() == n { Ok(()) } else {
        Err(format!("method `{}` `{}` butuh {} argumen, dapat {}", nama, v.jenis.nama(), n, arg.len()))
    };
    Some((|| match nama {
        "wrap_add" | "wrap_sub" | "wrap_mul" => {
            jumlah(1)?;
            if !matches!(v.jenis.isi, Isi::Bulat | Isi::TakBertanda) {
                return Err(format!("`{}` cuma untuk lajur bulat, bukan `{}`", nama, v.jenis.nama()));
            }
            let w = sebagai_vektor(&arg[0], v.jenis)?;
            let op = match nama { "wrap_add" => OpBulat::Tambah, "wrap_sub" => OpBulat::Kurang, _ => OpBulat::Kali };
            Ok(MetodeHasil::Vektor(bungkus(op, v, &w)))
        }
        "lanes_eq" | "lanes_ne" | "lanes_lt" | "lanes_le" | "lanes_gt" | "lanes_ge" => {
            jumlah(1)?;
            if v.jenis.isi == Isi::Penanda { return Err(format!("`{}` atas penanda `{}`", nama, v.jenis.nama())); }
            let w = sebagai_vektor(&arg[0], v.jenis)?;
            Ok(MetodeHasil::Vektor(banding(nama, v, &w)?))
        }
        "all" | "any" => {
            jumlah(0)?;
            if v.jenis.isi != Isi::Penanda { return Err(format!("`{}` cuma untuk penanda, bukan `{}`", nama, v.jenis.nama())); }
            let mut it = (0..v.jenis.n as usize).map(|i| v.baca(i) == Skalar::Bool(true));
            Ok(MetodeHasil::Skalar(Skalar::Bool(if nama == "all" { it.all(|b| b) } else { it.any(|b| b) })))
        }
        _ => {
            // `mask.select(a, b)`: lajur `a` di tempat penanda benar, `b` di tempat lain.
            jumlah(2)?;
            if v.jenis.isi != Isi::Penanda { return Err(format!("`select` cuma untuk penanda, bukan `{}`", v.jenis.nama())); }
            let jenis = match (&arg[0], &arg[1]) {
                (Operand::Vek(x), _) | (_, Operand::Vek(x)) => x.jenis,
                _ => return Err("`select` butuh vektor di salah satu argumennya".to_string()),
            };
            if jenis.n != v.jenis.n || jenis.lebar != v.jenis.lebar {
                return Err(format!("`select`: penanda `{}` tidak cocok dengan `{}`", v.jenis.nama(), jenis.nama()));
            }
            let (a, b) = (sebagai_vektor(&arg[0], jenis)?, sebagai_vektor(&arg[1], jenis)?);
            let mut h = Lajur::nol(jenis);
            for i in 0..jenis.n as usize {
                let s = if v.baca(i) == Skalar::Bool(true) { a.baca(i) } else { b.baca(i) };
                h.tulis(i, s)?;
            }
            Ok(MetodeHasil::Vektor(h))
        }
    })())
}

/// Nama method P3c.
pub const METODE_P3C: &[&str] = &["wrap_add", "wrap_sub", "wrap_mul", "lanes_eq", "lanes_ne", "lanes_lt", "lanes_le",
    "lanes_gt", "lanes_ge", "all", "any", "select"];

// ── Reduksi dan method lajur bulat (aturan skalar 64 bit: luapan gagal keras, tidak pernah membungkus) ─────────

/// Kalimat luapan per lajur untuk operasi satu operand (`-x`, `abs`).
pub fn pesan_luber_lajur_satu(j: Jenis, i: impl std::fmt::Display, apa: impl std::fmt::Display) -> String {
    let (lo, hi) = batas(j);
    format!("lajur ke-{} `{}`: hasil `{}` di luar {}..{}", i, j.nama(), apa, lo, hi)
}

/// Kalimat luapan hasil antara reduksi `sum` (urutan separuh-lipat, sama dengan LLVM).
pub fn pesan_luber_sum(j: Jenis, x: impl std::fmt::Display, y: impl std::fmt::Display) -> String {
    let (lo, hi) = batas(j);
    format!("`sum` atas `{}`: hasil antara `{} + {}` di luar {}..{}", j.nama(), x, y, lo, hi)
}

fn per_lajur_bulat(v: &Lajur, f: impl Fn(i128) -> (Option<i128>, String)) -> Result<Lajur, String> {
    let (lo, hi) = batas(v.jenis);
    let mut h = Lajur::nol(v.jenis);
    for i in 0..v.jenis.n as usize {
        let (r, apa) = f(bulat(v.baca(i)));
        match r {
            Some(r) if (lo..=hi).contains(&r) => h.tulis(i, Skalar::Bulat(r))?,
            _ => return Err(pesan_luber_lajur_satu(v.jenis, i, apa)),
        }
    }
    Ok(h)
}

fn metode_bulat(nama: &str, v: &Lajur, arg: &[Operand], jumlah: &dyn Fn(usize) -> Result<(), String>)
    -> Result<MetodeHasil, String> {
    let n = v.jenis.n as usize;
    let lipat_bulat = |f: &dyn Fn(i128, i128) -> Result<i128, String>| -> Result<Skalar, String> {
        let mut x: Vec<i128> = (0..n).map(|i| bulat(v.baca(i))).collect();
        while x.len() > 1 {
            let h = x.len() / 2;
            x = (0..h).map(|i| f(x[i], x[i + h])).collect::<Result<_, _>>()?;
        }
        Ok(Skalar::Bulat(x[0]))
    };
    match nama {
        "sum" => {
            jumlah(0)?;
            let (lo, hi) = batas(v.jenis);
            lipat_bulat(&|a, b| Some(a + b).filter(|r| (lo..=hi).contains(r))
                .ok_or_else(|| pesan_luber_sum(v.jenis, a, b))).map(MetodeHasil::Skalar)
        }
        "min_lane" => { jumlah(0)?; lipat_bulat(&|a, b| Ok(a.min(b))).map(MetodeHasil::Skalar) }
        "max_lane" => { jumlah(0)?; lipat_bulat(&|a, b| Ok(a.max(b))).map(MetodeHasil::Skalar) }
        "abs" => { jumlah(0)?; per_lajur_bulat(v, |x| (Some(x.abs()), format!("abs({})", x))).map(MetodeHasil::Vektor) }
        _ => {
            jumlah(1)?;
            let w = sebagai_vektor(&arg[0], v.jenis)?;
            let mut h = Lajur::nol(v.jenis);
            for i in 0..n {
                let (a, b) = (bulat(v.baca(i)), bulat(w.baca(i)));
                h.tulis(i, Skalar::Bulat(if nama == "min" { a.min(b) } else { a.max(b) }))?;
            }
            Ok(MetodeHasil::Vektor(h))
        }
    }
}

// ── P3-muat: muat/simpan larik dengan SATU pemeriksaan rentang ─────────────────────────────────────────────

/// Method vektor yang bekerja dengan larik (dilayani stdlib, bukan `metode`).
pub const METODE_LARIK: &[&str] = &["store", "to_array", "shuffle"];

/// Rentang `i..i+N` untuk `T::load`/`v.store` atas larik sepanjang `len`: indeks negatif DITOLAK (muat lajur tidak
/// menghitung dari belakang), rentang yang melewati ujung ditolak — satu pemeriksaan untuk N lajur.
pub fn rentang_muat(j: Jenis, apa: &str, i: i128, len: usize) -> Result<usize, String> {
    let n = j.n as i128;
    if i < 0 { return Err(pesan_muat_negatif(apa, i, j.n)); }
    if i + n > len as i128 { return Err(pesan_muat_rentang(apa, i, i + n, len)); }
    Ok(i as usize)
}

/// Kalimat indeks negatif `load`/`store` (juga diisi LLVM saat jalan).
pub fn pesan_muat_negatif(apa: &str, i: impl fmt::Display, n: u8) -> String {
    format!("`{}`: indeks {} negatif — muat lajur tidak menghitung dari belakang (tulis `len(xs) - {}` untuk {} elemen \
             terakhir)", apa, i, n, n)
}

/// Kalimat rentang `i..akhir` yang melewati ujung larik.
pub fn pesan_muat_rentang(apa: &str, i: impl fmt::Display, akhir: impl fmt::Display, len: impl fmt::Display) -> String {
    format!("`{}`: rentang {}..{} di luar larik sepanjang {}", apa, i, akhir, len)
}

/// Nilai yang ditulis `v.store` ke elemen `idx` larik: menurut GOLONGAN (keputusan Agus 2026-12-11) — lajur bulat ke
/// elemen `int`, lajur pecahan ke elemen pecahan; `f32xN` ke elemen `float` melebar, `f64xN` ke elemen `f32` ditolak.
/// `elem` = isi lama elemen itu (`None` kalau bukan angka), `nama_elem` = tipenya untuk kalimat.
pub fn nilai_simpan(j: Jenis, apa: &str, idx: usize, elem: Option<Skalar>, nama_elem: &str, lajur: Skalar)
    -> Result<Skalar, String> {
    match (j.isi, elem) {
        (Isi::Bulat | Isi::TakBertanda, Some(Skalar::Bulat(_))) => Ok(lajur),
        (Isi::Pecahan, Some(Skalar::F64(_))) => Ok(Skalar::F64(pecahan(lajur))),
        (Isi::Pecahan, Some(Skalar::F32(_))) if j.lebar == 32 => Ok(lajur),
        _ => Err(pesan_simpan_golongan(apa, idx, nama_elem, j)),
    }
}

/// Kalimat `store` ke elemen yang golongannya bukan golongan lajur.
pub fn pesan_simpan_golongan(apa: &str, idx: impl fmt::Display, nama_elem: &str, j: Jenis) -> String {
    let golongan = match j.isi { Isi::Pecahan if j.lebar == 32 => "f32", Isi::Pecahan => "float", _ => "int" };
    format!("`{}`: elemen ke-{} `{}`, lajur `{}` — muat dulu ke vektor sejenis", apa, idx, nama_elem, golongan)
}

/// Bit lajur untuk `s` di jenis `j` dengan aturan konstruktor (`Lajur::tulis`); `Err` = apa yang tidak bisa diisi.
fn ke_bits(j: Jenis, s: Skalar) -> Result<u64, String> {
    let salah = |apa: &str| Err(apa.to_string());
    Ok(match (j.isi, s) {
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
    })
}

// ── P3d: splat, shuffle, konversi antar-jenis ───────────────────────────────────────────────────────

/// `T::splat(x)`: satu skalar ke semua lajur, aturan konstruktor (bulat tepat, pecahan dibulatkan ke lebar lajur).
pub fn splat(j: Jenis, s: Skalar) -> Result<Lajur, String> {
    let u = ke_bits(j, s).map_err(|apa| pesan_splat(j.nama(), &apa))?;
    let mut l = Lajur::nol(j);
    for i in 0..j.n as usize { l.tulis_bits(i, u); }
    Ok(l)
}

/// Kalimat `T::splat(x)` yang isinya tidak bisa jadi lajur (`apa` = fragmen `Lajur::tulis`).
pub fn pesan_splat(nama: &str, apa: &str) -> String { format!("`{}::splat`: lajur tidak bisa berisi {}", nama, apa) }

/// `v.shuffle(idx)`: lajur `k` hasil = lajur `idx[k]` asal; jumlah indeks tepat N, tiap indeks `0..N-1` (negatif
/// DITOLAK — tidak menghitung dari belakang). `idx` sudah berupa bulat; jenis elemennya diperiksa pemanggil.
pub fn shuffle(v: &Lajur, idx: &[i128]) -> Result<Lajur, String> {
    let n = v.jenis.n as usize;
    if idx.len() != n { return Err(pesan_shuffle_jumlah(v.jenis, idx.len())); }
    let mut l = Lajur::nol(v.jenis);
    let b = v.jenis.bita();
    for (k, &i) in idx.iter().enumerate() {
        if i < 0 || i >= n as i128 { return Err(pesan_shuffle_rentang(v.jenis, k, i)); }
        let i = i as usize;
        l.bita[k * b..k * b + b].copy_from_slice(&v.bita[i * b..i * b + b]);
    }
    Ok(l)
}

pub fn pesan_shuffle_jumlah(j: Jenis, dapat: impl fmt::Display) -> String {
    format!("`{}.shuffle`: butuh {} indeks, dapat {}", j.nama(), j.n, dapat)
}

pub fn pesan_shuffle_rentang(j: Jenis, k: impl fmt::Display, i: impl fmt::Display) -> String {
    format!("`{}.shuffle`: indeks ke-{} bernilai {} di luar 0..{} — shuffle tidak menghitung dari belakang",
        j.nama(), k, i, j.n - 1)
}

/// Lebar skalar `konversi` untuk lajur bulat `j` (nama dan lebarnya, untuk kalimat `x as T`).
fn lebar_konversi(j: Jenis) -> (&'static str, crate::interpreter::konversi::Lebar) {
    use crate::interpreter::konversi::Lebar as L;
    match (j.isi, j.lebar) {
        (Isi::Bulat, 8) => ("i8", L::I8), (Isi::Bulat, 16) => ("i16", L::I16),
        (Isi::Bulat, 32) => ("i32", L::I32), (Isi::Bulat, _) => ("i64", L::I64),
        (_, 8) => ("u8", L::U8), (_, 16) => ("u16", L::U16), (_, 32) => ("u32", L::U32), _ => ("u64", L::U64),
    }
}

/// `U::from(v)`: tiap lajur lewat aturan SKALAR `x as T` (pecahan ke bulat dipotong; NaN, tak hingga, yang tidak muat
/// DITOLAK menyebut lajurnya); jumlah lajur harus sama; penanda tidak lewat `from`.
pub fn dari(tujuan: Jenis, v: &Lajur) -> Result<Lajur, String> {
    let apa = format!("{}::from", tujuan.nama());
    if v.jenis.isi == Isi::Penanda || tujuan.isi == Isi::Penanda {
        return Err(format!("`{}`: penanda tidak lewat `from` — ia lahir dari bandingan lajur (`lanes_lt`, …)", apa));
    }
    if v.jenis.n != tujuan.n {
        return Err(format!("`{}`: `{}` punya {} lajur, `{}` {}", apa, v.jenis.nama(), v.jenis.n, tujuan.nama(), tujuan.n));
    }
    let mut l = Lajur::nol(tujuan);
    for k in 0..tujuan.n as usize {
        let s = match (v.baca(k), tujuan.isi) {
            (Skalar::F32(f), Isi::Pecahan) if tujuan.lebar == 64 => Skalar::F64(f as f64),
            (Skalar::F64(f), Isi::Pecahan) if tujuan.lebar == 32 => Skalar::F32(f as f32),
            (s @ (Skalar::F32(_) | Skalar::F64(_)), Isi::Pecahan) => s,
            (Skalar::Bulat(n), Isi::Pecahan) if tujuan.lebar == 32 => Skalar::F32(n as f32),
            (Skalar::Bulat(n), Isi::Pecahan) => Skalar::F64(n as f64),
            (s, _) => {
                let (nama, lebar) = lebar_konversi(tujuan);
                let r = match s {
                    Skalar::F32(f) => crate::interpreter::konversi::float_ke_bulat(f as f64, nama, lebar),
                    Skalar::F64(f) => crate::interpreter::konversi::float_ke_bulat(f, nama, lebar),
                    Skalar::Bulat(n) => crate::interpreter::konversi::cek_muat(n, nama, lebar),
                    Skalar::Bool(_) => unreachable!("penanda ditolak di atas"),
                };
                Skalar::Bulat(r.map_err(|m| pesan_dari_lajur(tujuan, k, m))?)
            }
        };
        l.tulis(k, s)?;
    }
    Ok(l)
}

/// Kalimat gagal per lajur `U::from` — `sebab` adalah kalimat skalar `x as T` yang sama.
pub fn pesan_dari_lajur(tujuan: Jenis, k: impl fmt::Display, sebab: impl fmt::Display) -> String {
    format!("`{}::from`: lajur ke-{}: {}", tujuan.nama(), k, sebab)
}
