// Sapuan kesetaraan tampil pecahan C (src/llvm/pecahan.c) lawan aturan acuan Rust. Dijalankan lewat sapu_tampil.sh.
// Argumen: f32-semua | f64 <n> | desimal <n>. Keluar 1 kalau ada beda (paling banyak 20 dicetak).
extern "C" {
    fn jrg_tampil_f64(v: f64, p: *mut u8) -> u64;
    fn jrg_tampil_f32(v: f32, p: *mut u8) -> u64;
    fn jrg_desimal_f64(v: f64, nd: i32, p: *mut u8) -> u64;
    fn jrg_urai_f64(s: *const u8, n: u64, h: *mut f64) -> i32;
    fn jrg_urai_f32(s: *const u8, n: u64, h: *mut f32) -> i32;
}

/// Digit desimal tepat titik tengah a dan tetangga atasnya (a hingga, positif): (A + B) / 2 atas teks `{:.1100}`.
fn tengah(a: f64) -> Option<String> {
    let b = f64::from_bits(a.to_bits() + 1);
    if !b.is_finite() { return None; }
    let (sa, sb) = (format!("{:.1100}", a), format!("{:.1100}", b));
    let (ia, fa) = sa.split_once('.').unwrap();
    let (ib, fb) = sb.split_once('.').unwrap();
    let w = ia.len().max(ib.len());
    let da: Vec<u8> = format!("{:0>w$}{}", ia, fa).bytes().map(|c| c - b'0').collect();
    let db: Vec<u8> = format!("{:0>w$}{}", ib, fb).bytes().map(|c| c - b'0').collect();
    let mut jum = vec![0u8; da.len() + 1];
    let mut bawa = 0;
    for i in (0..da.len()).rev() { let t = da[i] + db[i] + bawa; jum[i + 1] = t % 10; bawa = t / 10; }
    jum[0] = bawa;
    let mut hasil = Vec::with_capacity(jum.len() + 1);
    let mut sisa = 0u8;
    for d in jum.iter().chain(std::iter::once(&0)) { let t = sisa * 10 + d; hasil.push(t / 2); sisa = t % 2; }
    let bulat = w + 1;
    let teks: String = hasil.iter().map(|d| (d + b'0') as char).collect();
    let (i, f) = teks.split_at(bulat);
    Some(format!("{}.{}", i.trim_start_matches('0').to_string() + "0", f.trim_end_matches('0')))
}

fn urai_satu(s: &str, lapor: &mut dyn FnMut(String, &str, &str)) {
    let mut h64 = 0f64;
    let mut h32 = 0f32;
    let c64 = unsafe { jrg_urai_f64(s.as_ptr(), s.len() as u64, &mut h64) };
    let c32 = unsafe { jrg_urai_f32(s.as_ptr(), s.len() as u64, &mut h32) };
    let r64 = s.parse::<f64>().ok();
    let r32 = s.parse::<f32>().ok();
    let t64 = if c64 == 0 { Some(h64) } else { None };
    let t32 = if c32 == 0 { Some(h32) } else { None };
    let sama64 = match (t64, r64) { (Some(x), Some(y)) => x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan()), (None, None) => true, _ => false };
    let sama32 = match (t32, r32) { (Some(x), Some(y)) => x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan()), (None, None) => true, _ => false };
    let pendek: String = s.chars().take(80).collect();
    if !sama64 { lapor(format!("f64 {pendek:?}"), &format!("{t64:?}"), &format!("{r64:?}")); }
    if !sama32 { lapor(format!("f32 {pendek:?}"), &format!("{t32:?}"), &format!("{r32:?}")); }
}

fn acuan64(n: f64) -> String {
    if n.fract() == 0.0 && n.is_finite() { format!("{:.1}", n) } else { format!("{}", n) }
}

fn acuan32(f: f32) -> String {
    let bulat = f - f == 0.0 && (f >= 8388608.0 || f <= -8388608.0 || f == (f as i32) as f32);
    if bulat { format!("{:.1}", f) } else { format!("{}", f) }
}

struct Acak(u64);
impl Acak {
    fn u(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 }
    fn f64(&mut self) -> f64 {
        let r = self.u();
        match r % 4 {
            0 => f64::from_bits(self.u()),
            1 => (self.u() % 2_000_000) as f64 / [1.0, 10.0, 100.0, 1000.0][(r >> 8) as usize % 4],
            2 => f64::from_bits(self.u() >> 12),
            _ => f64::from_bits((self.u() & 0x800f_ffff_ffff_ffff) | ((1023 + (r >> 8) % 120 - 60) << 52)),
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut buf = vec![0u8; 2048];
    let mut beda = 0u64;
    let mut lapor = |nilai: String, c: &str, r: &str| {
        beda += 1;
        if beda <= 20 { eprintln!("BEDA {nilai}: C {c:?} acuan {r:?}"); }
    };
    let n: u64 = a.get(2).map(|s| s.parse().unwrap()).unwrap_or(0);
    match a[1].as_str() {
        "f32-semua" => {
            for b in 0..=u32::MAX {
                let f = f32::from_bits(b);
                let k = unsafe { jrg_tampil_f32(f, buf.as_mut_ptr()) } as usize;
                let c = std::str::from_utf8(&buf[..k]).unwrap();
                let r = acuan32(f);
                if c != r { lapor(format!("{b:#x}"), c, &r); }
            }
            println!("2^32 f32, {beda} beda");
        }
        "f64" => {
            let mut g = Acak(0x9e3779b97f4a7c15);
            for _ in 0..n {
                let f = g.f64();
                let k = unsafe { jrg_tampil_f64(f, buf.as_mut_ptr()) } as usize;
                let c = std::str::from_utf8(&buf[..k]).unwrap();
                let r = acuan64(f);
                if c != r { lapor(format!("{:#x}", f.to_bits()), c, &r); }
            }
            println!("{n} f64, {beda} beda");
        }
        "desimal" => {
            let mut g = Acak(0x2545f4914f6cdd1d);
            for i in 0..n {
                let f = g.f64();
                let nd = if i % 64 == 0 { (g.u() % 1101) as i32 } else { (g.u() % 20) as i32 };
                let k = unsafe { jrg_desimal_f64(f, nd, buf.as_mut_ptr()) } as usize;
                let c = std::str::from_utf8(&buf[..k]).unwrap();
                let r = format!("{:.*}", nd as usize, f);
                if c != r { lapor(format!("{:#x} .{nd}", f.to_bits()), c, &r); }
            }
            println!("{n} desimal, {beda} beda");
        }
        "urai" => {
            let mut g = Acak(0x51633e2d4b7f9a11);
            let tetap = ["0", "-0", "1", ".5", "5.", ".", "e5", "1e", "1e+", "1e-5", "1E5", "+1", "--1", "inf", "-Infinity",
                "NaN", "nan", "infx", "1_0", " 1", "1 ", "0x10", "1e400", "1e-400", "2.4703282292062327e-324",
                "2.4703282292062328e-324", "1.7976931348623158e308", "1.7976931348623159e308", "3.4028236e38", "1e99999999999"];
            for t in tetap { urai_satu(t, &mut lapor); }
            for i in 0..n {
                let f = g.f64().abs();
                let teks = match i % 5 {
                    0 => format!("{}", f),
                    1 => format!("{:e}", f),
                    2 => match tengah(if f.is_finite() { f } else { 1.5 }) { Some(t) => t, None => continue },
                    3 => {
                        let mut t = tengah(if f.is_finite() { f } else { 1.5 }).unwrap_or_else(|| "1".into());
                        if g.u() % 2 == 0 { t.push_str("0000000000001"); } else {
                            // tepat di bawah tengah: kurangi satu di digit terakhir
                            let mut b: Vec<u8> = t.into_bytes();
                            let mut j = b.len() - 1;
                            loop { if b[j] == b'.' { j -= 1; continue; } if b[j] > b'0' { b[j] -= 1; break; } b[j] = b'9'; j -= 1; }
                            t = String::from_utf8(b).unwrap(); t.push_str("99999");
                        }
                        t
                    }
                    _ => {
                        let abjad = b"0123456789..ee+-";
                        let pj = 1 + g.u() % if g.u() % 50 == 0 { 900 } else { 30 };
                        let mut t: String = (0..pj).map(|_| abjad[(g.u() % 16) as usize] as char).collect();
                        if g.u() % 3 == 0 { t = format!("{}e{}", &t.replace(['e', '+', '-'], ""), g.u() as i64 % 400); }
                        t
                    }
                };
                urai_satu(&teks, &mut lapor);
            }
            println!("{n} urai, {beda} beda");
        }
        _ => panic!("mode: f32-semua | f64 <n> | desimal <n>"),
    }
    std::process::exit(if beda > 0 { 1 } else { 0 });
}
