---
judul: Catatan rilis 0.6.5
menu: Catatan rilis
ringkas: Rilis 0.6.5 JawaRustGo++ — LLVM jadi mesin utama, dasar bilangan bulat berlebar pilihan; isi 0.6.4.
---
## 0.6.5

Rilis perawatan. Perilaku program tidak berubah: IR LLVM yang dihasilkan untuk 667 program uji sama persis byte demi
byte dengan 0.6.4.

- **Backend `--emit-llvm` menjadi mesin utama JRG.** Pengembangan berikutnya dipusatkan di sana; interpreter, VM, JIT
  dan WebAssembly tetap didukung dan diuji, tapi untuk sementara tidak mendapat fitur baru.
- **Langkah pertama menuju bilangan bulat berlebar pilihan.** Lebar `int` milik program sekarang diputuskan di satu
  tempat di dalam kompilator LLVM, persiapan untuk `i32` dan `i128` di samping `int` 64 bit. Untuk sekarang `int`
  tetap 64 bit di backend itu.
- Repo sumber: `cargo test` di salinan publik tidak lagi gagal karena pesan bawaan berbahasa Inggris.

## 0.6.4

0.6.4 membawa `--bebas` (program JRG sebagai kernel tanpa sistem operasi), backend `--emit-llvm` yang jauh lebih dekat
ke interpreter dan VM, `--jit` yang lebih cepat, dan sekitar seratus perbaikan keamanan dari audit. Beberapa perubahan
bisa membuat program lama berperilaku lain; daftarnya di bawah.

### Baru

- **`--bebas`: program JRG jadi kernel x86_64 tanpa sistem operasi.** `jrgc f.jrg --bebas` menyusun program jadi kernel
  yang boot di QEMU; `--img` membuat image UEFI untuk flashdisk, `--layar` memakai konsol framebuffer, `--berkas DIR`
  menanam sistem berkas RAM. `asli::` menyentuh port, memori, MSR, interupsi, tabel halaman dan layar; papan ketik
  PS/2 dan USB (xHCI) terbaca lewat `tok()`.
- **`Option` bisa diurutkan**, seperti di Rust: `None < Some(..)`, dua `Some` dibandingkan isinya. `<`, `sort`,
  `sort_desc`, `min`/`max` atas daftar hasil yang mungkin kosong sekarang jalan.
- **`jrgm lint` memperingatkan SQL yang disusun dari data** (`"SELECT .. " + nama`, templat) **dan perintah lewat
  `sh -c`**, dengan lokasi dan jalan keluarnya (`?` dan argumen terpisah).
- **LSP**: `references`, `documentHighlight`, `prepareRename`, `rename`.
- **Pesan menuntun untuk kebiasaan bahasa lain** (`elif`, `def`, `function`, `for (;;)`, ternary `?:`): satu galat
  yang menyebut padanan JRG, bukan galat beruntun.
- Mesin [Praktik](../index.html) di situs ini memakai VM bytecode di WebAssembly, jadi rekursi dalam jalan di peramban.

### Bisa memutus program lama

- **`json::stringify`, `json::pretty` dan `dok::json_encode` menolak struct yang punya field privat.** Dulu field
  privat ikut tertulis ke JSON (mis. hash sandi), padahal `json::get`/`keys` menyembunyikannya. Sekarang tidak ada
  yang bocor dan tidak ada yang dibuang diam-diam: pesannya menyebut field-nya dan jalan keluarnya (beri `pub`, atau
  susun dict berisi field yang boleh keluar).
- **`int` lawan `float` dibandingkan tepat.** `9007199254740993 == 9007199254740992.0` dulu `true`, karena bilangan
  bulat dibulatkan dulu ke `float`; jadi `==` tidak transitif dan `sort` atas angka campur bisa salah urut.
- **`a |> f(x)` berarti `f(a, x)` di semua mesin, dan `a` dievaluasi lebih dulu.** `--vm`/`--jit` dulu
  menjalankannya sebagai `(f(x))(a)`; argumen bernama dan sebar (`a |> f(b: 1)`, `a |> f(...xs)`) sekarang benar.
- **`spawn |x| { .. }` menolak nama yang belum ada**, dan `spawn { .. }` selalu membawa SALINAN variabel.
- **Lebar, panjang dan jumlah negatif disebut apa adanya** (`str::center: lebar tidak boleh negatif`), bukan
  "index tidak boleh negatif".

### Lebih cepat dan lebih konsisten

- `--emit-llvm` menjawab sama dengan interpreter dan VM di 651 dari 690 program uji (dulu 629); sisanya ditolak keras
  dengan alasan yang disebut, terutama `int` 64 bit di backend itu. Di antaranya `a.fill(v)` yang dulu menjawab salah
  tanpa pesan, `s.parse_int()`, sebar varian enum ke struct, dan `defer` dengan argumen bernama.
- `--jit`: tujuh dari sembilan kernel acuan dalam 1,3 kali waktu `--emit-llvm`; angkanya di [Benchmark](benchmark.html).

### Keamanan

Sekitar seratus temuan audit ditutup sejak 0.6.1, di antaranya:

- `--emit-llvm` dan `--bebas`: beberapa use-after-free (arena yang dipulihkan di loop, pola alternasi yang ditangkap
  closure, pelepasan handle FFI), nilai `let` yang ikut berubah lewat salinan dangkal, field privat yang terbaca lewat
  wadah campur, dan `var f: fn` belum diisi yang dipanggil.
- `--bebas`: `asli::` tidak bisa lagi melepas atau memetakan ulang bingkai yang masih dipakai atau halaman penjaga;
  sistem berkas RAM tidak menyimpan penunjuk basi; `--berkas` tidak mengikuti tautan simbolik keluar folder.
- `dok::serve`/WebSocket: satu koneksi tidak bisa lagi menghabiskan anggaran badan server; `HEAD`/`204` tanpa badan.
- `dok::render` tidak bisa diputari lewat `<!-- <script>` di dalam `<script>` atau entitas angka (`&#58`).
- `re::` tidak lagi beku pada pengulangan bersarang atas pola kosong; `jwt::verify` tidak lagi kuadratik.
- `wasm::batas_langkah` tidak bisa diputari; LEB128 kepanjangan ditolak.
- Field privat tidak lagi bisa disalin lewat sebar ke struct atau varian lain.
- `let`/`const` tidak bisa lagi ditulis ulang di dalam `select ... default`, kapasitas `make_chan` atau nilai bawaan
  field.

Rincian lengkapnya di [CHANGELOG.md](https://github.com/Kodok-Kejepit/jrg/blob/main/CHANGELOG.md).

## Memasang

Lihat [Pasang](pasang.html). Biner tersedia untuk Linux (x86_64, aarch64), macOS (Intel, Apple Silicon), Windows
(x86_64), dan Termux, masing-masing dengan checksum SHA-256. Arsipnya sudah membawa runtime untuk `--emit-llvm`, jadi
yang perlu dipasang sendiri cuma `clang`.

## Yang belum

Lihat [Yang belum jadi](batasan.html).
