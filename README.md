# anyengine

Evaluate JavaScript from Rust in the engine of your choice, or in several. Cargo features decide
which engines are compiled in, and you pick one at runtime. The API is the same for all of them.

```toml
[dependencies]
anyengine = { path = "../anyengine", features = ["quickjs_ng_embedded", "quickjs_bellard_embedded"] }
```

```rust
use anyengine::{Engine, Value};

let mut js = Engine::quickjs_bellard();
js.eval("const greet = (name) => `hello ${name}`").unwrap();
js.eval("console.log(greet('world'))").unwrap(); // prints: hello world
assert_eq!(js.eval("8 + 8").unwrap(), Value::Number(16.0));

for mut js in [Engine::quickjs_bellard(), Engine::quickjs_ng()] {
    let error = js.eval("null.x").unwrap_err();
    assert_eq!(error.name, "TypeError");
}
```

## Engines

Each constructor exists only if its feature is on.
test262 is the official JavaScript conformance suite.

| Feature | Constructor | Version | Engine comes as | test262 |
|---|---|---|---|---|
| `v8_google_chrome` | `Engine::v8()` | V8 15.8 | prebuilt library | 98.6% |
| `javascriptcore_apple_safari` | `Engine::javascriptcore()` | WebKitGTK 2.54.6 | source, 11 min | 96.2% |
| `spidermonkey_mozilla_firefox` | `Engine::spidermonkey()` | SpiderMonkey 153 | prebuilt library | 98.7% |
| `quickjs_bellard_embedded` | `Engine::quickjs_bellard()` | QuickJS 2026-06-04 | source, 20 s | 81.7% |
| `quickjs_ng_embedded` | `Engine::quickjs_ng()` | QuickJS-ng 0.18 | source, 20 s | 83.1% |
| `libjs_ladybird` | `Engine::libjs()` | LibJS, newest from `libjs-sys` | source, 2 min | 99.2% |

Times are for a first build on two CPU cores, without downloads. Most of what the QuickJS engines
miss is `Intl` and `Temporal`, which these versions do not have.

Any combination works, including all six.

## How engines are kept apart

Engines contain different versions of the same libraries, under the same names. So the build puts the
name of an engine's feature before every name in it: `JS_Eval` in QuickJS-ng becomes
`quickjs_ng_embedded_JS_Eval`. That covers the engine and all the C++ and Rust code it contains. Engines
share only Rust's standard library and the system's C and C++ libraries. If a name is missed, or an engine needs
anything else from outside itself, the build fails.

`engines/` has one crate per engine, and `prefix/` does the prefixing.

## Building

`cargo build` does everything, and everything it builds stays in cargo's `target` directory. Bellard's
QuickJS is a git submodule, so clone with `git clone --recurse-submodules`. Cargo does that by itself when
anyengine is a git dependency.

* anyengine builds only on and for Linux, and has been tested only on x86-64. It needs binutils and a
  C++ compiler.
* V8 and SpiderMonkey are the `v8` and `mozjs` crates, which download a prebuilt library. SpiderMonkey's
  Rust code is not in that library, so cargo compiles it.
* LibJS comes from the `main` branch of [libjs-sys](https://github.com/tukijs/libjs-sys), as its releases on
  crates.io are withdrawn. Its Rust code is compiled, and its C++ libraries are downloaded, into
  `~/.cargo/libjs-cache`. It needs Rust 1.98.
* JavaScriptCore has no prebuilt library to use, so it is compiled. The build downloads WebKit, ICU,
  Clang and Ninja into `target`. It works only on and for x86-64 Linux with glibc, and needs a few system
  packages; if any are missing, it stops and prints the `apt install` line. Debug and release builds each
  compile their own copy.
* V8 and SpiderMonkey need different versions of `icu_calendar` that cargo will not combine by itself.
  Cargo reads patches only from the program being built, so a program that enables both has to repeat the
  `[patch.crates-io]` section of anyengine's `Cargo.toml`.

Features add up across a dependency tree, so a library that uses anyengine should leave the choice
of engines to the application.

## What is the same everywhere, and what is not

`eval` runs a script (not a module), then the promise jobs it queued, and returns the completion
value. `eval_with_filename` also takes the file name to show in stack traces. `console` is provided.
Error class names agree between engines; messages and stack traces do not.

There is no event loop, so there are no timers, and promises that wait for other threads, such as
those from `WebAssembly.compile` and `Atomics.waitAsync`, do not settle. (`new WebAssembly.Module`
works in the browser engines.) `import` of other files is not supported. Nothing limits how long a
script runs or how much memory it uses, so do not treat an `Engine` as a sandbox.

## Tests

```sh
cargo test --release --all-features
```

This is one test, in one program that contains all six engines. It runs everything through each of
them in the same process: checks of the API, then test262. It uses every core, and takes
about 25 minutes on two.

Tests that need modules or test262's `$262` host object (about 4%) are skipped, as is the `staging`
directory. Percentages are of the tests that ran. Known failures are listed in
`tests/all/test262/expected`; any other failure fails the run.

## License

MIT. The engines have their own licenses: V8 is BSD-3-Clause, SpiderMonkey MPL-2.0, JavaScriptCore
LGPL-2.0-or-later and BSD-2-Clause, both QuickJS versions MIT, and LibJS BSD-2-Clause. Statically linking LGPL code puts
conditions on how you distribute your program.
