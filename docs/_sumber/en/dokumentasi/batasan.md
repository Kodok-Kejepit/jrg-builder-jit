---
judul: Not done yet
ringkas: The known shortcomings of JRG 0.6.5.
---
## Language

- **Enum discriminants** (`enum E { A = 5 }`) do not exist yet. Map variants to numbers with a `match`.
- **No `async`/`await`.** Concurrency uses goroutines and channels; each goroutine is an OS thread, so it suits tens to
  hundreds of tasks, not millions.
- **Type annotations are not enforced.** The type's name is checked, its contents are not.
- **`for` with one name gives the index**, also over ranges. This is deliberate but often surprising; see
  [Control flow](kendali.html#for).
- **A closure that calls itself** is never freed from memory. Use a named `fn`.
- **Number widths cannot be chosen freely yet.** `int` is 128 bits on the interpreter, VM and JIT, and 64 bits on
  `--emit-llvm`. User-chosen `i32`/`i64`/`i128` and `f32`/`f64`/`f128` are being designed, starting from the LLVM
  backend.

## Backend LLVM {#backend-llvm}

The interpreter and the VM run the whole language. `--emit-llvm` answers the same as both on 651 of 690 test programs;
the rest are refused with the reason, never answered wrongly in silence:

- **integers beyond 64 bits**: an overflowing computation fails with a message naming the real result;
- **one kind per place**: variables, elements and fields hold one kind there, so a program that fills one place with
  changing kinds (accepted by the interpreter because annotations are not enforced) is refused;
- **built-in array functions** (`arr::map` and friends) handed over as a value through an unannotated parameter and
  then called with a callback;
- **casts to pointers** (`x as *const int`);
- an array literal mixing `Some(..)` and `None` cannot be sorted yet (an array of `Option` results from a function can).

Canvas programs packaged as APKs use this backend, so the same limits apply there.

## Kernel `--bebas`

- x86_64 only, one CPU core; goroutines run as coroutines, not in parallel.
- No networking or sound yet. `dok::` beyond its numeric part, `http::`, `py::`/`js::`/`php::`/`lua::` and other
  functions that need an operating system are refused at build time by name.
- Tested in QEMU and through a UEFI image; real hardware is only partly tried.

## Library

- **Time is always UTC.** `time::format` does not know time zones yet.
- **The canvas window** needs a build with `--features canvas`; by default it draws to a file or to the browser.
- **No central package registry yet.** Dependencies come from local folders or git repositories.
- **Java/Kotlin FFI is not available inside an APK yet.**
- **Callbacks from C into JRG functions** (a function as an `extern "C"` argument) do not exist yet; all three engines
  answer `Err`.

## Tools and platforms

- **Windows**: binaries are built and tested in CI, but the terminal editor and REPL line editing on Windows have not
  been tried on a real machine.
- **WebAssembly output** (`--emit-wasm`, the fifth engine) works but is still young; figures in
  [Benchmark](benchmark.html).

If you find a wrong result with no error message, that counts as a serious bug. Report it on
[GitHub](https://github.com/Kodok-Kejepit/jrg/issues) with the program.
