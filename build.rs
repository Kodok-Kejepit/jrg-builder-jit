// build.rs — C pecahan yang SAMA dengan runtime LLVM (`ryu.c`, `pecahan.c`, `pecahan128.c`) ikut dikompilasi ke
// `jrgc`, supaya literal dan nilai `f128` di acuan dan LLVM lahir dari satu definisi (rencana pecahan P4, butir 2).
// Nama `jrg_*` jadi `jrgc_*`: jembatan dan `wasm-rt` ditaut bersama C runtime program yang memakai nama aslinya.
use std::{env, fs, path::PathBuf};

const SUMBER: [&str; 3] = ["src/llvm/ryu.c", "src/llvm/pecahan.c", "src/llvm/pecahan128.c"];

/// Fungsi ekspor: baris tak berawalan spasi/`static` yang memuat ` jrg_nama(`.
fn nama_ekspor(c: &str) -> Vec<String> {
    let mut v = Vec::new();
    for baris in c.lines() {
        // Nama hasil penyambungan token tidak terlihat pemindai ini, jadi tidak diganti `jrgc_` (simbol ganda di wasm).
        assert!(!(baris.contains("##") && baris.contains("jrg_")), "nama `jrg_` dari makro `##`: {baris}");
        if baris.starts_with(char::is_whitespace) || baris.starts_with("static") || baris.starts_with("/*") { continue; }
        if let Some(i) = baris.find(" jrg_") {
            let nama: String = baris[i + 1..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            if baris[i + 1 + nama.len()..].starts_with('(') && !v.contains(&nama) { v.push(nama); }
        }
    }
    v
}

fn main() {
    let mut gabung = String::new();
    for s in SUMBER {
        println!("cargo:rerun-if-changed={s}");
        gabung.push_str(&fs::read_to_string(s).unwrap_or_else(|e| panic!("{s}: {e}")));
        gabung.push('\n');
    }
    let c = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("pecahan_jrgc.c");
    fs::write(&c, &gabung).expect("menulis pecahan_jrgc.c");
    let mut b = cc::Build::new();
    b.file(&c).opt_level(2).warnings(false).flag_if_supported("-ffreestanding").flag_if_supported("-fno-builtin");
    // `cl.exe` tidak punya `__int128`: di MSVC pakai clang (runner Windows membawanya), kecuali CC dipasang sendiri.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") && env::var_os("CC").is_none() { b.compiler("clang"); }
    let nama = nama_ekspor(&gabung);
    assert!(nama.len() >= 20, "build.rs: cuma {} fungsi `jrg_*` ditemukan di C pecahan", nama.len());
    for n in &nama { b.define(n, Some(&*n.replacen("jrg_", "jrgc_", 1))); }
    b.compile("jrgpecahan");
}
