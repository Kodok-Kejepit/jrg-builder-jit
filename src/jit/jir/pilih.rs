//! Cabang kecil yang murni jadi pilihan tanpa cabang (if-conversion): kedua jalur yang cuma konstanta/aritmetika
//! tanpa jaga dan bertemu di satu blok dijalankan dua-duanya, argumen titik temunya dipilih `Inst::Pilih` (rantai
//! `match` atas data acak dulu salah tebak cabang tiap putaran; Cranelift tidak melakukannya sendiri).

use std::collections::HashMap;

use super::{Akhir, Blok, Fungsi, Inst, Nilai, Tipe};

/// Batas instruksi kedua jalur per konversi: keduanya selalu dijalankan.
const MAKS: usize = 12;

fn murni(i: &Inst) -> bool {
    matches!(i, Inst::KonstI { .. } | Inst::KonstF { .. } | Inst::Biner { jaga: None, .. } | Inst::Unar { jaga: None, .. }
        | Inst::Pilih { .. })
}

fn ganti(i: &mut Inst, peta: &HashMap<Nilai, Nilai>) {
    let g = |v: &mut Nilai| if let Some(x) = peta.get(v) { *v = *x };
    match i {
        Inst::Biner { a, b, .. } => { g(a); g(b); }
        Inst::Unar { a, .. } => g(a),
        Inst::Pilih { jika, ya, tidak, .. } => { g(jika); g(ya); g(tidak); }
        _ => {}
    }
}

fn penerus(a: &Option<Akhir>) -> Vec<usize> {
    match a {
        Some(Akhir::Lompat { ke, .. }) => vec![ke.0 as usize],
        Some(Akhir::Cabang { ya, tidak, .. }) => vec![ya.0 as usize, tidak.0 as usize],
        Some(Akhir::CabangVm { tujuan, .. }) => tujuan.iter().map(|t| t.0 .0 as usize).collect(),
        _ => Vec::new(),
    }
}

/// Jalur lurus murni dari `awal` (berargumen `args`) lewat blok berpendahulu tunggal sampai blok titik temu:
/// instruksinya (parameter diganti argumennya), blok yang dilewati, titik temunya, dan argumen ke sana.
fn jalur(f: &Fungsi, pred: &[usize], awal: usize, args: &[Nilai]) -> Option<(Vec<Inst>, Vec<usize>, usize, Vec<Nilai>)> {
    let (mut b, mut a) = (awal, args.to_vec());
    let (mut inst, mut lewat, mut peta) = (Vec::new(), Vec::new(), HashMap::new());
    loop {
        if pred[b] != 1 || b == f.masuk.0 as usize { return Some((inst, lewat, b, a)); }
        let d = &f.blok[b];
        if lewat.len() > 16 || d.params.len() != a.len() || !d.inst.iter().all(murni) { return None; }
        for (p, v) in d.params.iter().zip(&a) { peta.insert(*p, *v); }
        for i in &d.inst {
            let mut x = i.clone();
            ganti(&mut x, &peta);
            inst.push(x);
        }
        lewat.push(b);
        let Some(Akhir::Lompat { ke, args }) = &d.akhir else { return None };
        a = args.iter().map(|v| *peta.get(v).unwrap_or(v)).collect();
        b = ke.0 as usize;
        if inst.len() > MAKS { return None; }
    }
}

pub fn jalankan(f: &mut Fungsi) {
    loop {
        let mut pred = vec![0usize; f.blok.len()];
        for d in &f.blok { for p in penerus(&d.akhir) { pred[p] += 1; } }
        let mut berubah = false;
        for a in 0..f.blok.len() {
            let Some(Akhir::Cabang { kondisi, ya, ya_args, tidak, tidak_args }) = f.blok[a].akhir.clone() else { continue };
            if ya == tidak { continue; }
            let (Some(sy), Some(st)) = (jalur(f, &pred, ya.0 as usize, &ya_args), jalur(f, &pred, tidak.0 as usize, &tidak_args))
                else { continue };
            if sy.2 != st.2 || sy.2 == a || sy.0.len() + st.0.len() > MAKS || sy.1.contains(&a) || st.1.contains(&a) { continue; }
            // `select` atas 128 bit dibiarkan bercabang.
            if sy.3.iter().zip(&st.3).any(|(x, y)| x != y && f.tipe(*x) == Tipe::L) { continue; }
            let mut inst = sy.0;
            inst.extend(st.0);
            let mut args = Vec::new();
            for (x, y) in sy.3.iter().zip(&st.3) {
                if x == y { args.push(*x); continue; }
                let h = f.nilai_baru(f.tipe(*x));
                inst.push(Inst::Pilih { hasil: h, jika: kondisi, ya: *x, tidak: *y });
                args.push(h);
            }
            f.blok[a].inst.extend(inst);
            f.blok[a].akhir = Some(Akhir::Lompat { ke: Blok(sy.2 as u32), args });
            // Blok yang dilewati jadi tak terjangkau; isinya sudah pindah.
            for b in sy.1.iter().chain(&st.1) {
                f.blok[*b].inst.clear();
                f.blok[*b].akhir = Some(Akhir::KembaliUnit);
            }
            berubah = true;
            break;
        }
        if !berubah { break; }
    }
}
