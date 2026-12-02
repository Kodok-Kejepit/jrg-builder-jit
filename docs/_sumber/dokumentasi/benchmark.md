---
judul: Benchmark
ringkas: Seberapa cepat mesin-mesin JRG dibanding C dan Python, dan cara mengukurnya sendiri.
---
Angka di bawah diukur untuk 0.6.4 di mesin pengembang (Intel i5-1235U). Tiap angka adalah waktu terbaik dari tiga
putaran, dalam milidetik; lebih kecil lebih cepat.

## Mesin native: C, LLVM, WASM, JIT

Sembilan kernel `benchmarks/llvm`. Kolom C adalah program C setara (clang `-O2`); `--emit-llvm` adalah backend native
JRG, WASM adalah `--emit-wasm` yang dijalankan Node, dan JIT adalah `--jit`. Dua kernel tidak punya padanan C.

| Kernel | C | LLVM | WASM | JIT |
|---|---|---|---|---|
| `array_sort` | 281 | 348 | 545 | 1165 |
| `call_recursion` | 225 | 330 | 806 | 489 |
| `match_dispatch` | 201 | 210 | 725 | 531 |
| `mixed_report` | 89 | 83 | 256 | 496 |
| `numeric_kernel` | 232 | 232 | 305 | 239 |
| `output_throughput` | – | 68 | 268 | 119 |
| `string_ops` | 50 | 49 | 218 | 335 |
| `string_scan` | – | 32 | 150 | 155 |
| `struct_particles` | 311 | 309 | 488 | 367 |

Ringkasnya: `--emit-llvm` setara C untuk angka, teks, struct dan `mixed_report`, dan sedikit di belakang untuk
pengurutan, pemanggilan rekursif dan `match`. Teks (`string_ops`) yang dulu 3,5 kali lebih lambat dari C sekarang
setara. `--jit` berada di antara LLVM dan WASM, dan untuk angka murni (`numeric_kernel`) hampir sama dengan C.

## JRG lawan Python

Sembilan kernel `benchmarks/acuan`, untuk interpreter, VM (`--vm`), JIT (`--jit`) dan Python 3.14 atas program
setara.

| Kernel | interpreter | VM | JIT | Python |
|---|---|---|---|---|
| `array_tulis` | 423 | 102 | 12 | 83 |
| `dict_ops` | 115 | 57 | 40 | 36 |
| `fib` | 115 | 33 | 6 | 17 |
| `hof_closure` | 724 | 364 | 225 | 122 |
| `loop_angka` | 699 | 158 | 11 | 133 |
| `match_enum` | 453 | 165 | 27 | 99 |
| `struct_metode` | 576 | 231 | 40 | 65 |
| `teks` | 108 | 42 | 19 | 128 |
| `while_lokal` | 785 | 165 | 11 | 105 |

`--jit` lebih cepat dari Python di tujuh dari sembilan kernel (sampai belasan kali untuk loop angka), hampir sama di
`dict_ops`, dan masih kalah di `hof_closure`. VM bytecode umumnya sekitar dua sampai lima kali lebih cepat dari
interpreter pohon.

## Mengukur sendiri

```sh
ROUNDS=3 CPU=0 benchmarks/llvm/run.sh
sh benchmarks/acuan/jalankan.sh "$PWD/target/release/jrgc" 3
```

Path biner untuk skrip kedua wajib absolut. Perbedaan di bawah sekitar 6–10 persen tidak bisa dibedakan dari derau
pengukuran di mesin biasa. Untuk membuktikan sebuah perubahan lebih cepat, hitung instruksinya dengan
`valgrind --tool=callgrind`, jangan cuma membandingkan jam.
