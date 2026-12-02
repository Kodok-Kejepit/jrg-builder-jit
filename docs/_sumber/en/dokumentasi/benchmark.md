---
judul: Benchmark
ringkas: How fast JRG's engines are compared with C and Python, and how to measure it yourself.
---
The figures below were measured for 0.6.4 on the developer machine (Intel i5-1235U). Each figure is the best time of
three rounds, in milliseconds; smaller is faster.

## Native engines: C, LLVM, WASM, JIT

The nine `benchmarks/llvm` kernels. The C column is an equivalent C program (clang `-O2`); `--emit-llvm` is JRG's
native backend, WASM is `--emit-wasm` run by Node, and JIT is `--jit`. Two kernels have no C counterpart.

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

In short: `--emit-llvm` matches C on numbers, text, structs and `mixed_report`, and is slightly behind on sorting,
recursive calls and `match`. Text (`string_ops`), which used to be 3.5 times slower than C, now matches it. `--jit`
sits between LLVM and WASM, and for pure numbers (`numeric_kernel`) is almost the same as C.

## JRG against Python

The nine `benchmarks/acuan` kernels, for the interpreter, the VM (`--vm`), the JIT (`--jit`) and Python 3.14 running
an equivalent program.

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

`--jit` is faster than Python on seven of nine kernels (over ten times for number loops), about the same on
`dict_ops`, and still behind on `hof_closure`. The bytecode VM is generally two to five times faster than the
tree-walking interpreter.

## Measuring it yourself

```sh
ROUNDS=3 CPU=0 benchmarks/llvm/run.sh
sh benchmarks/acuan/jalankan.sh "$PWD/target/release/jrgc" 3
```

The binary path for the second script must be absolute. Differences below about 6–10 percent cannot be told apart from
measurement noise on an ordinary machine. To prove a change is faster, count its instructions with
`valgrind --tool=callgrind` rather than only comparing clocks.
