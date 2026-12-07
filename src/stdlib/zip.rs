// src/stdlib/zip.rs — `zip::`: membaca, membongkar dan membuat arsip ZIP, tanpa dependensi.
// Celah yang ditutup sejak lahir: zip-slip, tautan simbolik, bom zip, nama ganda atau ambigu, CRC dan ukuran bohong.

#[cfg(not(unix))]
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::interpreter::{err_value, ok_value, Value};
use crate::vm::vm::Vm;

/// Batas, penjaga nama dan pembaca daftar: satu definisi dengan runtime LLVM (`arsip_inti`).
pub use crate::arsip_inti::{periksa_nama, periksa_tabrakan, MAKS_ENTRI, MAKS_SATU, MAKS_TOTAL};
use crate::arsip_inti::{zip_daftar as baca_daftar, zip_isi as isi_entri};

const SIG_LOKAL: u32 = 0x0403_4b50;
const SIG_PUSAT: u32 = 0x0201_4b50;
const SIG_AKHIR: u32 = 0x0605_4b50;

pub fn register(vm: &mut Vm) {
    vm.def("zip::list", |a| crate::stdlib::sistem::lewat_hasil(a, |a| lewat_arsip("zip::list", a)));
    vm.def("zip::read", |a| crate::stdlib::sistem::lewat_hasil(a, |a| lewat_arsip("zip::read", a)));
    vm.def("zip::read_text", |a| crate::stdlib::sistem::lewat_hasil(a, |a| lewat_arsip("zip::read_text", a)));
    vm.def("zip::extract", |a| crate::stdlib::sistem::lewat_hasil(a, z_extract));
    vm.def("zip::create", |a| crate::stdlib::sistem::lewat_hasil(a, z_create));
}

/// Aturan nama jalur relatif, satu definisi dengan `fs::safe_join` dan runtime LLVM.
pub use crate::jalur_inti::alasan_jalur;

/// Berkas arsip lewat `host::baca_berkas` untuk inti bersama `arsip_inti`.
pub(crate) struct BacaJrgc;

impl crate::arsip_inti::Baca for BacaJrgc {
    fn baca(&self, jalur: &str) -> Result<Vec<u8>, String> {
        crate::host::baca_berkas(jalur).map_err(|e| crate::host::galat_io(&e))
    }
}

/// `zip::`/`tar::` `list`/`read`/`read_text` lewat `arsip_inti`; argumen bukan teks dijawab kalimat `teks_arg`
/// (argumen nama dulu, seperti urutan pemeriksaan acuan).
pub(crate) fn lewat_arsip(nama: &str, a: &[Value]) -> Result<Value, String> {
    let k: Vec<crate::nilai_k::NilaiK> = a.iter().map(crate::dok::numeric::ke_nilai).collect();
    if let Some(r) = crate::arsip_inti::panggil(nama, &k, &BacaJrgc) { return r.map(crate::dok::numeric::dari_keluar); }
    if !nama.ends_with("::list") { teks_arg(a, 1, nama)?; }
    teks_arg(a, 0, nama)?;
    unreachable!("dua teks dijawab arsip_inti")
}

fn teks_arg(a: &[Value], ke: usize, nama: &str) -> Result<String, String> {
    match a.get(ke) {
        Some(Value::Str(s)) => Ok(s.to_string()),
        Some(lain) => Err(format!("{}: argumen ke-{} harus string, dapat `{}`", nama, ke + 1, lain.type_name())),
        None => Err(format!("{}: argumen ke-{} wajib diisi", nama, ke + 1)),
    }
}

/// Baca berkas arsip lalu daftarnya; galat apa pun jadi `Err` berawalan nama builtin dan jalurnya.
fn buka(a: &[Value], nama: &str) -> Result<Result<(Vec<u8>, Vec<crate::arsip_inti::EntriZip>), Value>, String> {
    let jalur = teks_arg(a, 0, nama)?;
    let b = match crate::host::baca_berkas(&jalur) {
        Ok(b) => b,
        Err(e) => return Ok(Err(err_value(format!("{} '{}': {}", nama, jalur, crate::host::galat_io(&e))))),
    };
    Ok(match baca_daftar(&b) {
        Ok(d) => Ok((b, d)),
        Err(e) => Err(err_value(format!("{} '{}': {}", nama, jalur, e))),
    })
}

/// Folder `jalur` di bawah `akar`, dibuat bagian demi bagian; bagian yang sudah ada harus folder SUNGGUHAN,
/// bukan tautan simbolik — tautan di folder tujuan adalah jalan zip-slip yang kedua.
#[cfg_attr(unix, allow(dead_code))]
pub fn siapkan_folder(akar: &Path, bagian: &[&str]) -> Result<PathBuf, String> {
    let mut p = akar.to_path_buf();
    for (i, b) in bagian.iter().enumerate() {
        p.push(b);
        let nama = bagian[..=i].join("/");
        match std::fs::symlink_metadata(&p) {
            Ok(m) if m.is_dir() => {}
            Ok(m) if m.file_type().is_symlink() =>
                return Err(format!("`{}` di folder tujuan adalah tautan simbolik — tidak diikuti", nama)),
            Ok(_) => return Err(format!("`{}` sudah ada di folder tujuan dan bukan folder", nama)),
            Err(_) => std::fs::create_dir(&p).map_err(|e| format!("`{}`: {}", nama, crate::host::galat_io(&e)))?,
        }
    }
    Ok(p)
}

/// `zip::extract(arsip, folder)` → `Result<int>` (jumlah berkas). Seluruh daftar diperiksa SEBELUM satu byte
/// ditulis, dan berkas yang sudah ada tidak pernah ditimpa.
fn z_extract(a: &[Value]) -> Result<Value, String> {
    let tujuan = teks_arg(a, 1, "zip::extract")?;
    let (b, d) = match buka(a, "zip::extract")? { Ok(x) => x, Err(e) => return Ok(e) };
    let akar = PathBuf::from(&tujuan);
    if let Err(e) = std::fs::create_dir_all(&akar) {
        return Ok(err_value(format!("zip::extract '{}': {}", tujuan, crate::host::galat_io(&e))));
    }
    // Di Unix seluruh penulisan dianchor ke descriptor akar ini: komponen yang berubah jadi tautan setelah diperiksa
    // ditolak kernel, bukan diikuti (TOCTOU, laporan AGI-20261118-01).
    #[cfg(unix)]
    let akar_fd = match aman::buka_akar(&akar) {
        Ok(f) => f,
        Err(e) => return Ok(err_value(format!("zip::extract '{}': {}", tujuan, e))),
    };
    let mut ditulis = 0i128;
    for e in &d {
        let bagian: Vec<&str> = e.nama.trim_end_matches('/').split('/').collect();
        let nama_sampai = |i: usize| bagian[..=i].join("/");
        let hasil = (|| -> Result<(), String> {
            #[cfg(unix)]
            {
                use std::os::unix::io::AsRawFd;
                let fd = akar_fd.as_raw_fd();
                if e.folder { return aman::siapkan(fd, &bagian, nama_sampai); }
                let isi = isi_entri(&b, e)?;
                return aman::tulis(fd, &bagian, &isi, e.exe, nama_sampai);
            }
            #[cfg(not(unix))]
            {
                if e.folder { siapkan_folder(&akar, &bagian)?; return Ok(()); }
                let folder = siapkan_folder(&akar, &bagian[..bagian.len() - 1])?;
                let akhir = folder.join(bagian[bagian.len() - 1]);
                let isi = isi_entri(&b, e)?;
                let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&akhir)
                    .map_err(|g| format!("`{}`: {}", e.nama, crate::host::galat_io(&g)))?;
                let tulis = f.write_all(&isi).map_err(|g| format!("`{}`: {}", e.nama, crate::host::galat_io(&g)));
                drop(f);
                if let Err(g) = tulis { let _ = std::fs::remove_file(&akhir); return Err(g); }
                Ok(())
            }
        })();
        match hasil {
            Ok(()) => if !e.folder { ditulis += 1 },
            Err(g) => return Ok(err_value(format!("zip::extract '{}': {} ({} berkas sudah ditulis sebelumnya)",
                                                  tujuan, g, ditulis))),
        }
    }
    Ok(ok_value(Value::Int(ditulis)))
}

/// Penulisan ekstraksi tahan race symlink (TOCTOU): tiap komponen dibuka relatif ke descriptor induk yang DIPEGANG
/// dengan `openat(O_NOFOLLOW)`, jadi direktori yang diganti jadi tautan SESUDAH diperiksa ditolak kernel, bukan
/// diikuti. Hanya Unix; non-Unix tetap jalur nama lama. Rancangan: `dokumentasi/src/stdlib/zip.md`, AGI-20261118-01.
#[cfg(unix)]
pub mod aman {
    use std::ffi::CString;
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::path::Path;

    fn cstr(s: &str) -> Result<CString, String> {
        CString::new(s.as_bytes()).map_err(|_| format!("`{}`: nama memuat byte NUL", s))
    }

    /// Buka direktori akar ekstraksi sebagai descriptor berpenjaga. `O_NOFOLLOW` menolak akar yang sendirinya tautan.
    pub fn buka_akar(akar: &Path) -> Result<OwnedFd, String> {
        // `tujuan/` membuat kernel mengikuti tautan di komponen terakhir sebelum `O_NOFOLLOW` berlaku: garis
        // miring ekornya dibuang dulu (AGI-20261119-26). Induk folder tujuan dipilih program sendiri, jadi diikuti.
        let mut b = akar.as_os_str().as_bytes();
        while b.len() > 1 && b.ends_with(b"/") { b = &b[..b.len() - 1]; }
        let c = CString::new(b).map_err(|_| "folder tujuan memuat byte NUL".to_string())?;
        let fd = unsafe {
            libc::open(c.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        };
        if fd < 0 {
            let e = std::io::Error::last_os_error();
            if std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(b)).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err("folder tujuan adalah tautan simbolik — ditolak, karena isinya akan ditulis ke tempat lain".to_string());
            }
            return Err(format!("membuka folder tujuan: {}", crate::host::galat_io(&e)));
        }
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    /// Buka subdirektori `komp` relatif ke `induk`, membuatnya kalau belum ada. Komponen yang ternyata tautan
    /// simbolik atau bukan direktori ditolak (`O_NOFOLLOW`/`O_DIRECTORY`), itulah penangkal race-nya.
    fn masuk_folder(induk: RawFd, komp: &str, nama_penuh: &str) -> Result<OwnedFd, String> {
        let c = cstr(komp)?;
        let bendera = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        let buka = |fd: RawFd| unsafe { libc::openat(fd, c.as_ptr(), bendera) };
        let mut fd = buka(induk);
        if fd < 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::ENOENT) {
                if unsafe { libc::mkdirat(induk, c.as_ptr(), 0o777) } < 0 {
                    let m = std::io::Error::last_os_error();
                    if m.raw_os_error() != Some(libc::EEXIST) {
                        return Err(format!("`{}`: {}", nama_penuh, crate::host::galat_io(&m)));
                    }
                }
                fd = buka(induk);
            }
        }
        if fd < 0 {
            let e = std::io::Error::last_os_error();
            // `openat(O_DIRECTORY|O_NOFOLLOW)` atas tautan menjawab ENOTDIR (tautannya tidak diikuti, jadi tak dilihat
            // sebagai direktori), BUKAN ELOOP — jadi golongan sebenarnya dibaca dari `fstatat` no-follow, bukan errno.
            if matches!(e.raw_os_error(), Some(libc::ENOTDIR) | Some(libc::ELOOP)) && tautan_simbolik(induk, &c) {
                return Err(format!("`{}` di folder tujuan adalah tautan simbolik — tidak diikuti", nama_penuh));
            }
            return match e.raw_os_error() {
                Some(libc::ENOTDIR) | Some(libc::ELOOP) =>
                    Err(format!("`{}` di folder tujuan sudah ada dan bukan folder", nama_penuh)),
                _ => Err(format!("`{}`: {}", nama_penuh, crate::host::galat_io(&e))),
            };
        }
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    /// Apakah `komp` di dalam `induk` sebuah tautan simbolik? `fstatat` no-follow tidak membuka apa pun, jadi aman
    /// dari pemblokiran berkas khusus — dipakai hanya untuk memilih kalimat galat sesudah `openat` gagal.
    fn tautan_simbolik(induk: RawFd, komp: &std::ffi::CStr) -> bool {
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        let r = unsafe { libc::fstatat(induk, komp.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) };
        r == 0 && (st.st_mode & libc::S_IFMT) == libc::S_IFLNK
    }

    /// Telusuri `bagian` (semua komponen = folder), mengembalikan descriptor folder terdalam.
    fn telusuri<'a>(akar: RawFd, bagian: &[&str], nama: impl Fn(usize) -> String) -> Result<OwnedFd, String> {
        // Descriptor akar disalin agar rantainya seragam bertipe `OwnedFd` tanpa menutup akar aslinya.
        let dup = unsafe { libc::dup(akar) };
        if dup < 0 { return Err(format!("dup folder tujuan: {}", std::io::Error::last_os_error())); }
        let mut kini = unsafe { OwnedFd::from_raw_fd(dup) };
        for (i, b) in bagian.iter().enumerate() {
            kini = masuk_folder(kini.as_raw_fd(), b, &nama(i))?;
        }
        Ok(kini)
    }

    /// Buat folder `bagian` di bawah `akar`, aman dari race. Dipakai untuk entri folder arsip.
    pub fn siapkan(akar: RawFd, bagian: &[&str], nama: impl Fn(usize) -> String) -> Result<(), String> {
        telusuri(akar, bagian, nama).map(|_| ())
    }

    /// Tulis `isi` ke `bagian` (komponen terakhir = berkas) di bawah `akar`. Folder induknya ditelusuri no-follow,
    /// berkasnya dibuka `O_CREAT|O_EXCL|O_NOFOLLOW` relatif ke descriptor induk itu: tidak menimpa, tidak mengikuti tautan.
    pub fn tulis(akar: RawFd, bagian: &[&str], isi: &[u8], exe: bool, nama: impl Fn(usize) -> String) -> Result<(), String> {
        let (induk_bagian, berkas) = bagian.split_at(bagian.len() - 1);
        let induk = telusuri(akar, induk_bagian, &nama)?;
        let nama_penuh = nama(bagian.len() - 1);
        let c = cstr(berkas[0])?;
        let mode = if exe { 0o755 } else { 0o644 };
        let fd = unsafe {
            libc::openat(induk.as_raw_fd(), c.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC, mode as libc::c_uint)
        };
        if fd < 0 {
            let e = std::io::Error::last_os_error();
            return Err(format!("`{}`: {}", nama_penuh, crate::host::galat_io(&e)));
        }
        let mut f = unsafe { std::fs::File::from_raw_fd(fd) };
        let r = f.write_all(isi).map_err(|g| format!("`{}`: {}", nama_penuh, crate::host::galat_io(&g)));
        // `O_EXCL` memastikan berkas ini milik kita; menghapusnya saat gagal aman dari race nama karena lewat `unlinkat`.
        if r.is_err() {
            let induk_raw = induk.as_raw_fd();
            unsafe { libc::unlinkat(induk_raw, c.as_ptr(), 0); }
        }
        r
    }
}

/// `zip::create(arsip, isi)` → `Result<int>`: `isi` adalah dict nama → teks atau array byte, ditulis urut nama.
/// Nama diperiksa dengan aturan yang sama dengan pembacanya, jadi JRG tidak pernah membuat arsip zip-slip.
/// Nama diperiksa dengan aturan yang sama dengan pembacanya, jadi JRG tidak pernah membuat arsip zip-slip.
fn z_create(a: &[Value]) -> Result<Value, String> {
    let jalur = teks_arg(a, 0, "zip::create")?;
    let isi = match a.get(1) {
        Some(Value::Struct { name, fields }) if name == "dict" => fields,
        Some(lain) => return Err(format!("zip::create: argumen ke-2 harus dict nama → isi, dapat `{}`", lain.type_name())),
        None => return Err("zip::create: argumen ke-2 wajib diisi".into()),
    };
    let mut nama: Vec<&String> = isi.keys().collect();
    nama.sort();
    if nama.len() > MAKS_ENTRI { return Ok(err_value(format!("zip::create: {} entri, batasnya {}", nama.len(), MAKS_ENTRI))); }
    if let Err(g) = periksa_tabrakan(nama.iter().map(|n| n.as_str())) { return Ok(err_value(format!("zip::create: {}", g))); }
    let (mut keluar, mut pusat) = (Vec::new(), Vec::new());
    for n in &nama {
        if let Err(g) = periksa_nama(n) { return Ok(err_value(format!("zip::create: {}", g))); }
        let data: Vec<u8> = match &isi[*n] {
            Value::Str(s) => s.as_bytes().to_vec(),
            Value::Array(x) => crate::dok::crypto::array_ke_byte(x, "zip::create")?,
            lain => return Err(format!("zip::create: isi `{}` harus teks atau array byte, dapat `{}`", n, lain.type_name())),
        };
        if n.ends_with('/') && !data.is_empty() { return Ok(err_value(format!("zip::create: folder `{}` tidak boleh berisi", n))); }
        if data.len() as u64 >= 0xFFFF_FFFF || keluar.len() as u64 >= 0xFFFF_FFFF {
            return Ok(err_value("zip::create: lebih dari 4 GiB butuh ZIP64, yang tidak didukung".to_string()));
        }
        let mampat = crate::kompres::deflate(&data);
        let (metode, simpan) = if mampat.len() < data.len() { (8u16, mampat) } else { (0u16, data.clone()) };
        let crc = crate::kompres::crc32(&data);
        let lokal = keluar.len() as u32;
        let tambah = |v: &mut Vec<u8>, sig: u32| {
            v.extend_from_slice(&sig.to_le_bytes());
        };
        // Header lokal: versi 2.0, bit 11 = nama UTF-8, tanggal 1980-01-01 (arsip yang sama dari isi yang sama).
        tambah(&mut keluar, SIG_LOKAL);
        for x in [20u16, 0x0800, metode, 0, 0x21] { keluar.extend_from_slice(&x.to_le_bytes()); }
        for x in [crc, simpan.len() as u32, data.len() as u32] { keluar.extend_from_slice(&x.to_le_bytes()); }
        for x in [n.len() as u16, 0] { keluar.extend_from_slice(&x.to_le_bytes()); }
        keluar.extend_from_slice(n.as_bytes());
        keluar.extend_from_slice(&simpan);
        // Entri pusat: dibuat di Unix, mode 644 (berkas) atau 755 (folder).
        let mode: u32 = if n.ends_with('/') { 0o040_755 } else { 0o100_644 };
        tambah(&mut pusat, SIG_PUSAT);
        for x in [0x031Eu16, 20, 0x0800, metode, 0, 0x21] { pusat.extend_from_slice(&x.to_le_bytes()); }
        for x in [crc, simpan.len() as u32, data.len() as u32] { pusat.extend_from_slice(&x.to_le_bytes()); }
        for x in [n.len() as u16, 0, 0, 0, 0] { pusat.extend_from_slice(&x.to_le_bytes()); }
        for x in [mode << 16, lokal] { pusat.extend_from_slice(&x.to_le_bytes()); }
        pusat.extend_from_slice(n.as_bytes());
    }
    let awal_pusat = keluar.len() as u32;
    keluar.extend_from_slice(&pusat);
    keluar.extend_from_slice(&SIG_AKHIR.to_le_bytes());
    for x in [0u16, 0, nama.len() as u16, nama.len() as u16] { keluar.extend_from_slice(&x.to_le_bytes()); }
    for x in [pusat.len() as u32, awal_pusat] { keluar.extend_from_slice(&x.to_le_bytes()); }
    keluar.extend_from_slice(&0u16.to_le_bytes());
    Ok(match std::fs::write(&jalur, &keluar) {
        Ok(()) => ok_value(Value::Int(nama.len() as i128)),
        Err(e) => err_value(format!("zip::create '{}': {}", jalur, crate::host::galat_io(&e))),
    })
}

#[cfg(test)]
mod tes {
    use super::*;

    /// Satu entri arsip rakitan: nama pusat, nama di header lokal, isi (disimpan), mode Unix, ukuran yang DINYATAKAN.
    struct Rakit<'a> { nama: &'a str, lokal: &'a str, isi: &'a [u8], mode: u32, ukuran: Option<u32> }

    fn entri<'a>(nama: &'a str, isi: &'a [u8]) -> Rakit<'a> {
        Rakit { nama, lokal: nama, isi, mode: 0o100_644, ukuran: None }
    }

    /// Arsip "simpan" (metode 0) dari entri rakitan, tanpa pemeriksaan apa pun — bahan untuk arsip jahat.
    fn rakit(daftar: &[Rakit]) -> Vec<u8> {
        let (mut b, mut pusat) = (Vec::new(), Vec::new());
        for e in daftar {
            let crc = crate::kompres::crc32(e.isi);
            let uk = e.ukuran.unwrap_or(e.isi.len() as u32);
            let lokal = b.len() as u32;
            b.extend_from_slice(&SIG_LOKAL.to_le_bytes());
            for x in [20u16, 0x0800, 0, 0, 0x21] { b.extend_from_slice(&x.to_le_bytes()); }
            for x in [crc, e.isi.len() as u32, uk] { b.extend_from_slice(&x.to_le_bytes()); }
            for x in [e.lokal.len() as u16, 0] { b.extend_from_slice(&x.to_le_bytes()); }
            b.extend_from_slice(e.lokal.as_bytes());
            b.extend_from_slice(e.isi);
            pusat.extend_from_slice(&SIG_PUSAT.to_le_bytes());
            for x in [0x031Eu16, 20, 0x0800, 0, 0, 0x21] { pusat.extend_from_slice(&x.to_le_bytes()); }
            for x in [crc, e.isi.len() as u32, uk] { pusat.extend_from_slice(&x.to_le_bytes()); }
            for x in [e.nama.len() as u16, 0, 0, 0, 0] { pusat.extend_from_slice(&x.to_le_bytes()); }
            for x in [e.mode << 16, lokal] { pusat.extend_from_slice(&x.to_le_bytes()); }
            pusat.extend_from_slice(e.nama.as_bytes());
        }
        let awal = b.len() as u32;
        b.extend_from_slice(&pusat);
        b.extend_from_slice(&SIG_AKHIR.to_le_bytes());
        for x in [0u16, 0, daftar.len() as u16, daftar.len() as u16] { b.extend_from_slice(&x.to_le_bytes()); }
        for x in [pusat.len() as u32, awal] { b.extend_from_slice(&x.to_le_bytes()); }
        b.extend_from_slice(&0u16.to_le_bytes());
        b
    }

    fn tolak(b: &[u8], kata: &str) {
        match baca_daftar(b) {
            Ok(_) => panic!("arsip diterima, harusnya ditolak dengan `{}`", kata),
            Err(e) => assert!(e.contains(kata), "ditolak dengan kalimat lain: {}", e),
        }
    }

    #[test]
    fn nama_berbahaya_ditolak() {
        for n in ["../x", "a/../../x", "/etc/passwd", "C:/x", "a\\..\\x", "a//b", "./a", "", "a/\0b", "a\nb"] {
            assert!(periksa_nama(n).is_err(), "{:?} lolos", n);
        }
        for n in ["a.txt", "folder/", "folder/isi.txt", "nama..titik", "..a", "é/文"] {
            assert!(periksa_nama(n).is_ok(), "{:?} ditolak", n);
        }
    }

    #[test]
    fn arsip_sah_terbaca_utuh() {
        let b = rakit(&[entri("a.txt", b"halo"), entri("d/", b""), entri("d/b.bin", &[0, 255, 7])]);
        let d = baca_daftar(&b).expect("arsip sah ditolak");
        assert_eq!(d.iter().map(|e| e.nama.as_str()).collect::<Vec<_>>(), ["a.txt", "d/", "d/b.bin"]);
        assert_eq!(isi_entri(&b, &d[2]).unwrap(), vec![0, 255, 7]);
    }

    #[test]
    fn arsip_jahat_ditolak_sebelum_dibongkar() {
        tolak(&rakit(&[entri("../../.bashrc", b"x")]), "zip-slip");
        tolak(&rakit(&[Rakit { mode: 0o120_777, ..entri("tautan", b"/etc") }]), "tautan simbolik");
        tolak(&rakit(&[entri("A.txt", b"1"), entri("a.txt", b"2")]), "muncul dua kali");
        tolak(&rakit(&[entri("a", b"1"), entri("a/b", b"2")]), "berkas dan juga folder");
        tolak(&rakit(&[Rakit { lokal: "lain.txt", ..entri("aman.txt", b"x") }]), "berbeda dengan di header lokalnya");
        tolak(&rakit(&[Rakit { ukuran: Some(0xFFFF_FFFE), ..entri("bom", b"x") }]), "bom zip");
        // Bom bertumpuk: isi `a` memuat seluruh entri `b`, jadi rentang isi keduanya bertindihan.
        let dalam = rakit(&[entri("b", b"isi-b")]);
        let ujung = dalam.len() - 22 - (46 + 1);
        let mut luar = rakit(&[entri("a", &dalam[..ujung]), entri("b", b"isi-b")]);
        let geser = 30 + 1;
        let i = luar.len() - 22 - (46 + 1) + 42;
        luar[i..i + 4].copy_from_slice(&(geser as u32).to_le_bytes());
        tolak(&luar, "tumpang-tindih");
    }

    #[test]
    fn isi_yang_bohong_ketahuan() {
        let mut b = rakit(&[entri("a.txt", b"halo")]);
        b[30 + 5] ^= 1;
        let d = baca_daftar(&b).unwrap();
        assert!(isi_entri(&b, &d[0]).unwrap_err().contains("CRC"));
        let b = rakit(&[Rakit { ukuran: Some(10), ..entri("a.txt", b"halo") }]);
        let d = baca_daftar(&b).unwrap();
        assert!(isi_entri(&b, &d[0]).unwrap_err().contains("menyatakan 10"));
    }

    /// Penulisan ekstraksi menolak komponen direktori yang tautan simbolik lewat descriptor (`O_NOFOLLOW`), jadi
    /// serangan race (direktori diganti tautan setelah diperiksa) tidak bisa menulis ke luar folder tujuan.
    /// Deterministik: tautannya sudah ada saat `aman::tulis` dipanggil, yang membuktikan jalur no-follow-nya.
    #[cfg(unix)]
    #[test]
    fn ekstraksi_tidak_mengikuti_tautan_di_folder_tujuan() {
        use std::os::unix::io::AsRawFd;
        let dir = std::env::temp_dir().join(format!("jrg_ziprace_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let tujuan = dir.join("tujuan");
        let luar = dir.join("luar");
        std::fs::create_dir_all(&tujuan).unwrap();
        std::fs::create_dir_all(&luar).unwrap();
        // `sub` di folder tujuan adalah tautan ke `../luar` — persis keadaan sesudah race menang.
        std::os::unix::fs::symlink("../luar", tujuan.join("sub")).unwrap();
        let fd = aman::buka_akar(&tujuan).unwrap();
        let bagian = ["sub", "x.bin"];
        let r = aman::tulis(fd.as_raw_fd(), &bagian, b"rahasia", false, |i| bagian[..=i].join("/"));
        assert!(r.is_err(), "menulis lewat tautan direktori harus ditolak");
        assert!(r.unwrap_err().contains("tautan simbolik"), "pesannya menyebut tautan");
        assert!(!luar.join("x.bin").exists(), "tidak boleh ada berkas yang lolos ke luar folder tujuan");
        // AGI-20261119-26: folder tujuan yang sendirinya tautan ditolak juga kalau ditulis dengan garis miring ekor.
        let mut ekor = tujuan.join("sub").into_os_string();
        ekor.push("/");
        let e = aman::buka_akar(std::path::Path::new(&ekor)).err().expect("tautan bergaris miring ekor harus ditolak");
        assert!(e.contains("tautan simbolik"), "{}", e);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
