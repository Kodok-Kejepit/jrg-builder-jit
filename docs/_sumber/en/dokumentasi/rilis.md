---
judul: Release notes 0.6.5
menu: Release notes
ringkas: JawaRustGo++ 0.6.5 — LLVM becomes the main engine, groundwork for selectable integer widths; what 0.6.4 brought.
---
## 0.6.5

A maintenance release. Program behaviour does not change: the LLVM IR produced for 667 test programs is byte-for-byte
identical to 0.6.4.

- **The `--emit-llvm` backend becomes JRG's main engine.** Further development is focused there; the interpreter, the
  VM, the JIT and WebAssembly stay supported and tested, but get no new features for now.
- **A first step towards selectable integer widths.** The width of a program's `int` is now decided in one place
  inside the LLVM compiler, preparing for `i32` and `i128` next to the 64-bit `int`. For now `int` stays 64-bit on
  that backend.
- Source repository: `cargo test` in the public copy no longer fails because messages default to English.

## 0.6.4

0.6.4 brings `--bebas` (a JRG program as a kernel with no operating system), an `--emit-llvm` backend much closer to
the interpreter and the VM, a faster `--jit`, and about a hundred security fixes from the audit. Some changes can make
old programs behave differently; they are listed below.

### New

- **`--bebas`: a JRG program becomes an x86_64 kernel with no operating system.** `jrgc f.jrg --bebas` builds a kernel
  that boots in QEMU; `--img` makes a UEFI image for a USB stick, `--layar` uses a framebuffer console, `--berkas DIR`
  embeds a RAM file system. `asli::` reaches ports, memory, MSRs, interrupts, page tables and the screen; PS/2 and USB
  (xHCI) keyboards are read through `tok()`.
- **`Option` can be ordered**, as in Rust: `None < Some(..)`, two `Some` compare their contents. `<`, `sort`,
  `sort_desc`, `min`/`max` over lists of results that may be empty now work.
- **`jrgm lint` warns about SQL built from data** (`"SELECT .. " + name`, templates) **and commands run through
  `sh -c`**, with a location and the way out (`?` and separate arguments).
- **LSP**: `references`, `documentHighlight`, `prepareRename`, `rename`.
- **Guidance for habits from other languages** (`elif`, `def`, `function`, `for (;;)`, `?:` ternary): one error that
  names the JRG equivalent, not a cascade.
- The [Practice](../index.html) engine on this site runs the bytecode VM in WebAssembly, so deep recursion works in the
  browser.

### Can break old programs

- **`json::stringify`, `json::pretty` and `dok::json_encode` refuse a struct with private fields.** Private fields used
  to be written to the JSON (e.g. a password hash) even though `json::get`/`keys` hide them. Now nothing leaks and
  nothing is dropped silently: the message names the field and the way out (add `pub`, or build a dict holding the
  fields that may leave).
- **`int` against `float` compares exactly.** `9007199254740993 == 9007199254740992.0` used to be `true`, because the
  integer was rounded to a `float` first; so `==` was not transitive and `sort` over mixed numbers could misorder.
- **`a |> f(x)` means `f(a, x)` on every engine, and `a` is evaluated first.** `--vm`/`--jit` used to run it as
  `(f(x))(a)`; named and spread arguments (`a |> f(b: 1)`, `a |> f(...xs)`) are now right too.
- **`spawn |x| { .. }` refuses a name that does not exist yet**, and `spawn { .. }` always carries a COPY of variables.
- **Negative widths, lengths and counts are named as such** (`str::center: the width cannot be negative`), not as
  "the index cannot be negative".

### Faster and more consistent

- `--emit-llvm` answers the same as the interpreter and the VM on 651 of 690 test programs (629 before); the rest are
  refused loudly with the reason named, mostly the 64-bit `int` of that backend. Among them `a.fill(v)`, which used to
  answer wrongly without a message, `s.parse_int()`, spreading an enum variant into a struct, and `defer` with named
  arguments.
- `--jit`: seven of nine reference kernels within 1.3 times the time of `--emit-llvm`; figures in
  [Benchmark](benchmark.html).

### Security

About a hundred audit findings closed since 0.6.1, among them:

- `--emit-llvm` and `--bebas`: several use-after-free bugs (an arena restored inside a loop, alternative patterns
  captured by a closure, releasing FFI handles), `let` values changed through a shallow copy, private fields read
  through a mixed container, and calling an unassigned `var f: fn`.
- `--bebas`: `asli::` can no longer free or remap frames still in use or guard pages; the RAM file system keeps no
  stale pointers; `--berkas` does not follow symbolic links out of the folder.
- `dok::serve`/WebSocket: one connection can no longer use up the server's body budget; `HEAD`/`204` carry no body.
- `dok::render` can no longer be bypassed through `<!-- <script>` inside `<script>` or numeric entities (`&#58`).
- `re::` no longer freezes on nested repetition of an empty pattern; `jwt::verify` is no longer quadratic.
- `wasm::batas_langkah` can no longer be bypassed; overlong LEB128 is rejected.
- Private fields can no longer be copied by spreading into another struct or variant.
- `let`/`const` can no longer be reassigned inside `select ... default`, a `make_chan` capacity or a field default.

Full details in [CHANGELOG.md](https://github.com/Kodok-Kejepit/jrg/blob/main/CHANGELOG.md).

## Installing

See [Install](pasang.html). Binaries are available for Linux (x86_64, aarch64), macOS (Intel, Apple Silicon), Windows
(x86_64), and Termux, each with a SHA-256 checksum. The archives carry the runtime for `--emit-llvm`, so the only thing
to install yourself is `clang`.

## Not yet

See [Not done yet](batasan.html).
