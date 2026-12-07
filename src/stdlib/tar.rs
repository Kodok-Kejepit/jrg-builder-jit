// src/stdlib/tar.rs — `tar::`: arsip tar (ustar, POSIX pax, nama panjang GNU), juga `.tar.gz`, tanpa dependensi.
// Kelas celah pustaka tar bahasa lain ditutup sejak lahir: tar-slip, tautan, dua ukuran untuk satu entri, sparse.

#[cfg(not(unix))]
use std::io::Write;
use std::path::PathBuf;

use crate::interpreter::{err_value, ok_value, Value};
use crate::stdlib::zip::{lewat_arsip, periksa_nama, periksa_tabrakan, MAKS_ENTRI};
#[cfg(not(unix))]
use crate::stdlib::zip::siapkan_folder;
use crate::vm::vm::Vm;

/// Pembaca dan pemeriksa arsip: satu definisi dengan runtime LLVM (`arsip_inti`).
pub use crate::arsip_inti::{buka_mampat, tar_daftar as baca_daftar, EntriTar as Entri, Jenis, BLOK};

pub fn register(vm: &mut Vm) {
    vm.def("tar::list", |a| crate::stdlib::sistem::lewat_hasil(a, |a| lewat_arsip("tar::list", a)));
    vm.def("tar::read", |a| crate::stdlib::sistem::lewat_hasil(a, |a| lewat_arsip("tar::read", a)));
    vm.def("tar::read_text", |a| crate::stdlib::sistem::lewat_hasil(a, |a| lewat_arsip("tar::read_text", a)));
    vm.def("tar::extract", |a| crate::stdlib::sistem::lewat_hasil(a, t_extract));
    vm.def("tar::create", |a| crate::stdlib::sistem::lewat_hasil(a, t_create));
}

fn teks_arg(a: &[Value], ke: usize, nama: &str) -> Result<String, String> {
    match a.get(ke) {
        Some(Value::Str(s)) => Ok(s.to_string()),
        Some(lain) => Err(format!("{}: argumen ke-{} harus string, dapat `{}`", nama, ke + 1, lain.type_name())),
        None => Err(format!("{}: argumen ke-{} wajib diisi", nama, ke + 1)),
    }
}

/// Baca berkas arsip (gzip dibongkar) lalu daftarnya; galat apa pun jadi `Err` berawalan nama builtin dan jalurnya.
fn buka(a: &[Value], nama: &str) -> Result<Result<(Vec<u8>, Vec<Entri>), Value>, String> {
    let jalur = teks_arg(a, 0, nama)?;
    let b = match crate::host::baca_berkas(&jalur) {
        Ok(b) => b,
        Err(e) => return Ok(Err(err_value(format!("{} '{}': {}", nama, jalur, crate::host::galat_io(&e))))),
    };
    Ok(match buka_mampat(b).and_then(|b| baca_daftar(&b).map(|d| (b, d))) {
        Ok(x) => Ok(x),
        Err(e) => Err(err_value(format!("{} '{}': {}", nama, jalur, e))),
    })
}

/// `tar::extract(arsip, folder)` → `Result<int>` (jumlah berkas). Tautan, perangkat dan fifo ditolak, dan seluruh
/// daftar diperiksa SEBELUM satu byte ditulis; berkas yang sudah ada tidak pernah ditimpa, mode setuid tidak dibawa.
fn t_extract(a: &[Value]) -> Result<Value, String> {
    let tujuan = teks_arg(a, 1, "tar::extract")?;
    let (b, d) = match buka(a, "tar::extract")? { Ok(x) => x, Err(e) => return Ok(e) };
    if let Some(e) = d.iter().find(|e| !matches!(e.jenis, Jenis::Berkas | Jenis::Folder)) {
        let tujuan_t = if e.tautan.is_empty() { String::new() } else { format!(" ke `{}`", e.tautan) };
        return Ok(err_value(format!("tar::extract '{}': `{}` adalah {}{} — `tar::extract` tidak membuatnya (tautan bisa \
                                     menunjuk ke luar folder tujuan); tidak ada yang ditulis, lihat isinya dengan `tar::list`",
                                    tujuan, e.nama, e.jenis.kata(), tujuan_t)));
    }
    let akar = PathBuf::from(&tujuan);
    if let Err(e) = std::fs::create_dir_all(&akar) {
        return Ok(err_value(format!("tar::extract '{}': {}", tujuan, crate::host::galat_io(&e))));
    }
    // Sama dengan `zip::extract`: di Unix penulisan dianchor ke descriptor akar, tahan race symlink (AGI-20261118-01).
    #[cfg(unix)]
    let akar_fd = match crate::stdlib::zip::aman::buka_akar(&akar) {
        Ok(f) => f,
        Err(e) => return Ok(err_value(format!("tar::extract '{}': {}", tujuan, e))),
    };
    let mut ditulis = 0i128;
    for e in &d {
        let bagian: Vec<&str> = e.nama.trim_end_matches('/').split('/').collect();
        let nama_sampai = |i: usize| bagian[..=i].join("/");
        let hasil = (|| -> Result<(), String> {
            #[cfg(unix)]
            {
                use crate::stdlib::zip::aman;
                use std::os::unix::io::AsRawFd;
                let fd = akar_fd.as_raw_fd();
                if e.jenis == Jenis::Folder { return aman::siapkan(fd, &bagian, nama_sampai); }
                return aman::tulis(fd, &bagian, &b[e.data..e.data + e.ukuran as usize], e.exe, nama_sampai);
            }
            #[cfg(not(unix))]
            {
                if e.jenis == Jenis::Folder { siapkan_folder(&akar, &bagian)?; return Ok(()); }
                let folder = siapkan_folder(&akar, &bagian[..bagian.len() - 1])?;
                let akhir = folder.join(bagian[bagian.len() - 1]);
                let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&akhir)
                    .map_err(|g| format!("`{}`: {}", e.nama, crate::host::galat_io(&g)))?;
                let tulis = f.write_all(&b[e.data..e.data + e.ukuran as usize])
                    .map_err(|g| format!("`{}`: {}", e.nama, crate::host::galat_io(&g)));
                drop(f);
                if let Err(g) = tulis { let _ = std::fs::remove_file(&akhir); return Err(g); }
                Ok(())
            }
        })();
        match hasil {
            Ok(()) => if e.jenis == Jenis::Berkas { ditulis += 1 },
            Err(g) => return Ok(err_value(format!("tar::extract '{}': {} ({} berkas sudah ditulis sebelumnya)",
                                                  tujuan, g, ditulis))),
        }
    }
    Ok(ok_value(Value::Int(ditulis)))
}

fn kepala(nama: &[u8], ukuran: u64, jenis: u8) -> [u8; BLOK] {
    let mut h = [0u8; BLOK];
    h[..nama.len()].copy_from_slice(nama);
    let mode: &[u8] = if jenis == b'5' { b"0000755\0" } else { b"0000644\0" };
    h[100..108].copy_from_slice(mode);
    h[108..116].copy_from_slice(b"0000000\0");
    h[116..124].copy_from_slice(b"0000000\0");
    h[124..136].copy_from_slice(format!("{:011o}\0", ukuran).as_bytes());
    h[136..148].copy_from_slice(b"00000000000\0");
    h[156] = jenis;
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[148..156].copy_from_slice(b"        ");
    let cek: u32 = h.iter().map(|&x| x as u32).sum();
    h[148..156].copy_from_slice(format!("{:06o}\0 ", cek).as_bytes());
    h
}

/// Arsip tar dari pasangan nama → isi yang sudah urut; nama di atas 100 byte lewat kepala pax `path`.
pub fn rakit(isi: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut o = Vec::new();
    let pad = |o: &mut Vec<u8>| { let n = o.len().div_ceil(BLOK) * BLOK; o.resize(n, 0); };
    for (n, data) in isi {
        let jenis = if n.ends_with('/') { b'5' } else { b'0' };
        let nb = n.as_bytes();
        if nb.len() > 100 {
            let rek = |pj: usize| format!("{} path={}\n", pj, n);
            let mut pj = nb.len() + 7;
            while rek(pj).len() != pj { pj = rek(pj).len(); }
            o.extend_from_slice(&kepala(b"././@PaxHeader", pj as u64, b'x'));
            o.extend_from_slice(rek(pj).as_bytes());
            pad(&mut o);
        }
        // Nama yang dipotong cuma untuk pembaca tanpa pax; potongannya di batas karakter.
        let mut potong = nb.len().min(100);
        while !n.is_char_boundary(potong) { potong -= 1; }
        o.extend_from_slice(&kepala(&nb[..potong], data.len() as u64, jenis));
        o.extend_from_slice(data);
        pad(&mut o);
    }
    o.resize(o.len() + 2 * BLOK, 0);
    o.resize(o.len().div_ceil(10240) * 10240, 0);
    o
}

/// `tar::create(arsip, isi)` → `Result<int>`: `isi` dict nama → teks atau array byte (folder berakhiran `/`, isi kosong),
/// ditulis urut nama; jalur berakhiran `.gz`/`.tgz` dimampatkan gzip. Nama diperiksa dengan aturan pembacanya.
fn t_create(a: &[Value]) -> Result<Value, String> {
    let jalur = teks_arg(a, 0, "tar::create")?;
    let isi = match a.get(1) {
        Some(Value::Struct { name, fields }) if name == "dict" => fields,
        Some(lain) => return Err(format!("tar::create: argumen ke-2 harus dict nama → isi, dapat `{}`", lain.type_name())),
        None => return Err("tar::create: argumen ke-2 wajib diisi".into()),
    };
    let mut nama: Vec<&String> = isi.keys().collect();
    nama.sort();
    if nama.len() > MAKS_ENTRI { return Ok(err_value(format!("tar::create: {} entri, batasnya {}", nama.len(), MAKS_ENTRI))); }
    if let Err(g) = periksa_tabrakan(nama.iter().map(|n| n.as_str())) { return Ok(err_value(format!("tar::create: {}", g))); }
    let mut pasangan = Vec::with_capacity(nama.len());
    for n in &nama {
        if let Err(g) = periksa_nama(n) { return Ok(err_value(format!("tar::create: {}", g))); }
        let data: Vec<u8> = match &isi[*n] {
            Value::Str(s) => s.as_bytes().to_vec(),
            Value::Array(x) => crate::dok::crypto::array_ke_byte(x, "tar::create")?,
            lain => return Err(format!("tar::create: isi `{}` harus teks atau array byte, dapat `{}`", n, lain.type_name())),
        };
        if n.ends_with('/') && !data.is_empty() { return Ok(err_value(format!("tar::create: folder `{}` tidak boleh berisi", n))); }
        pasangan.push(((*n).clone(), data));
    }
    let mut keluar = rakit(&pasangan);
    if jalur.ends_with(".gz") || jalur.ends_with(".tgz") { keluar = crate::stdlib::gzip::mampatkan(&keluar); }
    Ok(match std::fs::write(&jalur, &keluar) {
        Ok(()) => ok_value(Value::Int(nama.len() as i128)),
        Err(e) => err_value(format!("tar::create '{}': {}", jalur, crate::host::galat_io(&e))),
    })
}

#[cfg(test)]
mod tes {
    use super::*;

    fn satu(nama: &[u8], isi: &[u8], jenis: u8) -> Vec<u8> {
        let mut o = kepala(nama, isi.len() as u64, jenis).to_vec();
        o.extend_from_slice(isi);
        o.resize(o.len().div_ceil(BLOK) * BLOK, 0);
        o
    }
    fn tutup(mut o: Vec<u8>) -> Vec<u8> { o.resize(o.len() + 2 * BLOK, 0); o }
    fn galat(b: &[u8]) -> String { baca_daftar(b).unwrap_err() }

    #[test]
    fn bolak_balik_nama_panjang_dan_gzip() {
        let panjang = format!("{}/akhir.txt", "folder-bernama-panjang".repeat(8));
        let isi = vec![("a/".to_string(), vec![]), ("a/b.txt".to_string(), b"halo".to_vec()),
                       (panjang.clone(), vec![7; 1000])];
        let b = rakit(&isi);
        assert_eq!(b.len() % 10240, 0);
        let d = baca_daftar(&b).unwrap();
        assert_eq!(d.iter().map(|e| e.nama.as_str()).collect::<Vec<_>>(), ["a/", "a/b.txt", panjang.as_str()]);
        assert_eq!(&b[d[1].data..d[1].data + 4], b"halo");
        assert_eq!(d[2].ukuran, 1000);
        let gz = buka_mampat(crate::stdlib::gzip::mampatkan(&b)).unwrap();
        assert_eq!(gz, b);
        // `./x` dari `tar -C d .`, dan folder `./` itu sendiri dilewati.
        let mut o = satu(b"./", b"", b'5');
        o.extend(satu(b"./x", b"1", b'0'));
        assert_eq!(baca_daftar(&tutup(o)).unwrap()[0].nama, "x");
        assert!(buka_mampat(b"BZh91AY".to_vec()).unwrap_err().contains("bzip2"));
    }

    #[test]
    fn arsip_jahat_ditolak() {
        assert!(galat(&tutup(satu(b"../luar", b"x", b'0'))).contains("tar-slip") || galat(&tutup(satu(b"../luar", b"x", b'0'))).contains(".."));
        assert!(galat(&tutup(satu(b"/etc/passwd", b"x", b'0'))).contains("absolut"));
        // Nama lewat pax juga diperiksa.
        let mut o = satu(b"p", b"19 path=../../evil\n", b'x');
        o.extend(satu(b"aman", b"x", b'0'));
        assert!(galat(&tutup(o)).contains(".."));
        // Dua ukuran untuk satu entri (kelas CVE-2025-62518).
        let mut o = satu(b"p", b"12 size=100\n", b'x');
        o.extend(satu(b"a", b"x", b'0'));
        assert!(galat(&tutup(o)).contains("dua ukuran"));
        let mut o = satu(b"p", b"6 a=1\n6 a=2\n", b'x');
        o.extend(satu(b"a", b"x", b'0'));
        assert!(galat(&tutup(o)).contains("dua kali"));
        let mut o = satu(b"p", b"99 path=x\n", b'x');
        o.extend(satu(b"a", b"x", b'0'));
        assert!(galat(&tutup(o)).contains("tidak cocok"));
        let mut o = satu(b"p", b"20 GNU.sparse.map=1\n", b'x');
        o.extend(satu(b"a", b"x", b'0'));
        assert!(galat(&tutup(o)).contains("sparse"));
        // Checksum, angka yang bukan oktal, terpotong, ekor liar, nama ganda, entri tanpa penanda akhir.
        let mut o = satu(b"a", b"x", b'0'); o[0] = b'b';
        assert!(galat(&tutup(o)).contains("checksum"));
        let mut h = kepala(b"a", 1, b'0'); h[124] = b'9';
        h[148..156].copy_from_slice(b"        ");
        let c: u32 = h.iter().map(|&x| x as u32).sum();
        h[148..156].copy_from_slice(format!("{:06o}\0 ", c).as_bytes());
        assert!(galat(&tutup(h.to_vec())).contains("bukan angka"));
        assert!(galat(&satu(b"a", &[1; 600], b'0')[..800]).contains("terpotong"));
        let mut o = tutup(satu(b"a", b"x", b'0')); o.push(1);
        assert!(galat(&o).contains("sesudah penanda akhir"));
        let mut o = satu(b"a", b"x", b'0'); o.extend(satu(b"A", b"y", b'0'));
        assert!(galat(&tutup(o)).contains("dua kali"));
        assert!(galat(&satu(b"a", b"x", b'0')).contains("penanda akhir"));
        let mut o = satu(b"a", b"x", b'0'); o.extend(satu(b"a/b", b"y", b'0'));
        assert!(galat(&tutup(o)).contains("berkas dan juga folder"));
        // Tautan dibaca (untuk daftar), tidak pernah tanpa tujuan; sparse GNU ditolak.
        let mut h = kepala(b"t", 0, b'2'); h[157..161].copy_from_slice(b"/etc");
        h[148..156].copy_from_slice(b"        ");
        let c: u32 = h.iter().map(|&x| x as u32).sum();
        h[148..156].copy_from_slice(format!("{:06o}\0 ", c).as_bytes());
        let d = baca_daftar(&tutup(h.to_vec())).unwrap();
        assert_eq!((d[0].jenis, d[0].tautan.as_str()), (Jenis::Symlink, "/etc"));
        assert!(galat(&tutup(satu(b"t", b"", b'2'))).contains("tanpa tujuan"));
        assert!(galat(&tutup(satu(b"s", b"", b'S'))).contains("sparse"));
    }
}
