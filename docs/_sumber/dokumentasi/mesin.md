---
judul: Empat mesin
ringkas: Interpreter, VM bytecode, JIT, dan backend LLVM, cara keempatnya dijaga tetap sama, dan mesin kelima yang menyusul.
---
Keempat mesin memakai bagian depan yang sama (pemindai dan pengurai), jadi sintaks dan pesan galat sintaksnya
identik. Bedanya ada di cara program dijalankan.

| | Interpreter | VM | JIT | LLVM native |
|---|---|---|---|---|
| perintah | `jrgc f.jrg` | `jrgc f.jrg --vm` | `jrgc f.jrg --jit` | `jrgc f.jrg --emit-llvm` |
| cara kerja | menjalankan pohon sintaks langsung | menerjemahkan ke bytecode lalu menjalankannya | VM yang mengompilasi bagian panas jadi kode mesin saat jalan | menerjemahkan ke LLVM IR, dikompilasi `clang` jadi kode mesin |
| bahasa | seluruhnya | seluruhnya | seluruhnya | semua berkas konformans, belum seluruh pustaka |
| goroutine | thread sistem | thread sistem | thread sistem | korutin di satu thread |
| cocok untuk | coba-coba, skrip | program yang perlu lebih cepat | perulangan berat tanpa langkah kompilasi | program jadi, biner mandiri, APK kanvas |

## Satu program, satu arti

Program yang jalan di dua mesin harus mencetak keluaran yang sama persis, termasuk pesan galatnya, letak kolomnya,
dan saat galat itu terjadi. Kalau dua mesin menjawab berbeda, salah satunya rusak dan diperbaiki, tidak dibiarkan
sebagai "perbedaan implementasi".

Ini dijaga dengan tabel program yang dijalankan di beberapa mesin sekaligus lalu keluarannya dibandingkan:

| Tabel | Isi | Jumlah |
|---|---|---|
| interpreter = VM | program yang keluarannya harus identik | 617 |
| ditolak keduanya | program yang harus ditolak dua mesin dengan pesan yang benar | 365 |
| interpreter = LLVM | program yang keluarannya harus identik | 311 |
| belum di LLVM | program yang ditolak LLVM dengan alasan yang jelas | 28 |
| konformans | berkas uji semantik lengkap | 11 dari 11 di ketiga mesin |

Angka ini dari versi 0.2.0; seluruh rangkaian ujinya berisi 851 tes. Tidak ada satu pun program yang diketahui
jalan di dua mesin dan menjawab berbeda.

## Interpreter

Mesin bawaan. Paling cepat mulai, dan pesan galatnya membawa jejak pemanggilan. Goroutine di sini adalah thread
sistem operasi sungguhan.

## VM

Program diterjemahkan dulu jadi instruksi bytecode yang ringkas, lalu dijalankan. Untuk perulangan dan pemanggilan
fungsi yang berat, VM jauh lebih cepat daripada interpreter. Galatnya menunjuk baris dan kolom yang sama persis.

## JIT

`--jit` menjalankan program di VM sambil mencatat bagian mana yang sering jalan. Fungsi dan perulangan yang panas
dikompilasi jadi kode mesin di tengah jalan, termasuk yang memegang struct, enum, larik, dan teks. Kalau kode mesin
menemui kasus di luar tebakannya (luapan 64 bit, jenis yang berganti), ia menyerahkan sisanya ke VM tepat di
instruksi itu, jadi jawabannya dan pesan galatnya sama persis dengan `--vm`.

`JRG_JIT_LOG=ringkas` melaporkan fungsi yang dikompilasi, yang ditolak beserta alasannya, dan berapa kali kode mesin
menyerahkan ke VM.

## LLVM native

Sejak 0.6.5 ini mesin utama JRG: pengembangan berikutnya dipusatkan di sini, dan mesin lain nanti mengikutinya.
`--emit-llvm` menghasilkan program native yang berdiri sendiri. Untuk angka, teks dan struct kecepatannya setara C,
dan sedikit di belakang untuk pengurutan, rekursi dan `match` (lihat [Benchmark](benchmark.html)).

Yang perlu diketahui:

- Bilangan bulat di sini 64 bit, bukan 128. Luapan tetap diperiksa, dan angka yang tidak muat ditolak dengan
  menyebut `i128`.
  Lebar pilihan (`i32`, `i64`, `i128`) sedang disiapkan.
- Konkurensi berjalan sebagai korutin di satu thread: `spawn`, channel, dan `select` bekerja, tapi tidak paralel.
  Kebuntuan dilaporkan, tidak menggantung.
- Fitur yang belum didukung ditolak saat kompilasi dengan alasannya, tidak pernah menghasilkan program yang salah.
  Daftarnya di [Yang belum jadi](batasan.html#backend-llvm).

## WebAssembly (mesin kelima, sedang dibuat)

Mesin kelima sedang dibuat: ia mengompilasi program JRG jadi modul WebAssembly, jadi program yang sama jalan di
peramban atau di Node tanpa membawa interpreter. Jalurnya lewat LLVM IR yang sama dengan backend native, dengan
sasaran `wasm32` (WASI), jadi arti, optimisasi, dan tabel ujinya ikut: tiap program di tabel interpreter = LLVM sekaligus
jadi pemeriksa paritas WebAssembly. `jrgc --emit-wasm` sudah bisa dipakai; angkanya di [Benchmark](benchmark.html).

Ini berbeda dengan mesin [Praktik](../index.html) di situs ini, yang menjalankan VM bytecode JRG yang dikompilasi ke
WebAssembly, dan dengan `wasm::`, yang menjalankan modul `.wasm` *buatan orang lain* dari JRG.

## Kernel tanpa sistem operasi (`--bebas`)

`jrgc f.jrg --bebas` menyusun program JRG jadi kernel x86_64 yang boot tanpa sistem operasi, memakai codegen yang sama
dengan `--emit-llvm` di atas pustaka C kecil milik JRG. Jalankan di QEMU, atau tulis image UEFI ke flashdisk dengan
`--img jrg.img`. `--layar` membuka konsol layar, `--berkas DIR` menanam folder itu sebagai sistem berkas RAM yang
dibaca dan ditulis `fs::`, dan `tok()` membaca papan ketik PS/2 atau USB. `asli::` menyentuh port, memori, MSR,
interupsi, tabel halaman dan layar; di mesin lain `asli::` ditolak dengan satu kalimat.
