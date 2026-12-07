// src/inti_mini.rs — builtin yang dilayani jembatan mini runtime (`runtime/src/mini.rs`): intinya bersama `jrgc`
// dan `no_std`, jadi biner `--emit-llvm` cuma butuh pustaka jembatan sebagai cadangan dan kernel `--bebas` menerimanya.
// Inti bersama baru didaftarkan DI SINI (satu tempat), bukan di `codegen_jembatan.rs`.

/// Apakah `nama` dilayani jembatan mini? Hasil berbentuk struct (`dok::stat_linreg`) selalu diserahkan ke jembatan;
/// `::field` atas dict berkunci itu juga dijawab mini.
pub fn dilayani(nama: &str) -> bool {
    (crate::numerik_inti::NAMA.contains(&nama) && nama != "dok::stat_linreg")
        || crate::teks_inti::NAMA.contains(&nama) || crate::semver_inti::NAMA.contains(&nama)
        || crate::gzip_inti::NAMA.contains(&nama) || crate::xml_inti::NAMA.contains(&nama)
        || crate::url_inti::NAMA.contains(&nama)
        || crate::toml_inti::NAMA.contains(&nama) || crate::form_inti::NAMA.contains(&nama)
        || crate::web_inti::NAMA.contains(&nama) || crate::jalur_inti::NAMA.contains(&nama)
        || crate::arsip_inti::NAMA.contains(&nama)
        || nama == "dok::json_decode" || nama == "::field"
}
