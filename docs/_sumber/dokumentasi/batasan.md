---
judul: Yang belum jadi
ringkas: Kekurangan JRG 0.6.5 yang sudah diketahui.
---
## Bahasa

- **Diskriminan enum** (`enum E { A = 5 }`) belum ada. Pemetaan varian ke angka ditulis dengan `match`.
- **Tidak ada `async`/`await`.** Konkurensi memakai goroutine dan channel; tiap goroutine adalah thread sistem, jadi
  cocok untuk puluhan sampai ratusan tugas, bukan jutaan.
- **Anotasi tipe tidak ditegakkan.** Nama tipenya diperiksa, isinya tidak.
- **`for` dengan satu nama memberi indeks**, juga untuk rentang. Ini disengaja, tapi sering mengejutkan; lihat
  [Kendali alur](kendali.html#for).
- **Closure yang memanggil dirinya sendiri** tidak pernah dibebaskan dari memori. Pakai `fn` bernama.
- **Lebar bilangan belum bisa dipilih bebas.** `int` di interpreter, VM dan JIT 128 bit, di `--emit-llvm` 64 bit.
  Tipe `i32`/`i64`/`i128` dan `f32`/`f64`/`f128` yang dipilih sendiri sedang dirancang, mulai dari backend LLVM.

## Backend LLVM {#backend-llvm}

Interpreter dan VM menjalankan seluruh bahasa. `--emit-llvm` menjawab sama dengan keduanya di 651 dari 690 program uji;
sisanya ditolak dengan alasannya, tidak pernah dijawab salah diam-diam:

- **bilangan bulat di atas 64 bit**: hitungan yang meluap gagal dengan pesan yang menyebut hasil sebenarnya;
- **satu jenis per tempat**: variabel, elemen dan field punya satu jenis di sana, jadi program yang mengisi satu
  tempat dengan jenis berganti-ganti (yang diterima interpreter karena anotasi tidak ditegakkan) ditolak;
- **fungsi bawaan pengolah larik** (`arr::map` dan kawan-kawan) yang diserahkan sebagai nilai lewat parameter tanpa
  anotasi lalu dipanggil dengan callback;
- **cast ke pointer** (`x as *const int`);
- larik literal yang mencampur `Some(..)` dan `None` belum bisa diurutkan (larik hasil fungsi ber-`Option` bisa).

Program kanvas yang dibungkus jadi APK memakai backend ini, jadi batasan yang sama berlaku di sana.

## Kernel `--bebas`

- Cuma x86_64, satu inti CPU; goroutine berjalan sebagai korutin, tidak paralel.
- Belum ada jaringan dan kartu suara. `dok::` selain bagian numeriknya, `http::`, `py::`/`js::`/`php::`/`lua::` dan
  fungsi lain yang butuh sistem operasi ditolak saat menyusun dengan namanya.
- Diuji di QEMU dan lewat image UEFI; mesin sungguhan baru dicoba sebagian.

## Pustaka

- **Waktu selalu UTC.** `time::format` belum mengenal zona waktu.
- **Jendela kanvas** butuh build dengan `--features canvas`; bawaannya menggambar ke berkas atau ke peramban.
- **Belum ada registri paket pusat.** Dependensi diambil dari folder lokal atau repositori git.
- **FFI Java/Kotlin belum tersedia di dalam APK.**
- **Callback dari C ke fungsi JRG** (fungsi sebagai argumen `extern "C"`) belum ada; ketiga mesin menjawabnya `Err`.

## Perkakas dan platform

- **Windows**: biner dibangun dan diuji di CI, tapi editor terminal dan penyuntingan baris REPL di Windows belum
  pernah dicoba di mesin sungguhan.

Kalau kamu menemukan perilaku yang salah tanpa pesan galat, itu dianggap bug serius. Laporkan di
[GitHub](https://github.com/Kodok-Kejepit/jrg/issues) beserta programnya.
