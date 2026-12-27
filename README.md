# anyengine

Run JavaScript from Rust in V8, JavaScriptCore, SpiderMonkey, QuickJS, QuickJS-ng or LibJS. Turn on the
engines you want, and pick one at runtime.

## Use it in your program

You need Linux on x86-64 and Rust 1.98 or newer.

**1. Install what the build needs.** On Ubuntu or Debian:

```sh
sudo apt install g++ binutils curl tar gzip libclang-dev
```

For only the two QuickJS engines, `g++` and `binutils` are enough.

**2. Add anyengine to your `Cargo.toml`**, with the engines you want from [the table below](#engines):

```toml
[dependencies]
anyengine = { git = "https://github.com/luisfonsivevo/anyengine", features = ["quickjs_ng_embedded"] }
```

**3. If you turn on SpiderMonkey together with V8 or LibJS, add this too.** SpiderMonkey needs an older
version of a crate that they also use, and cargo refuses to build without it. It downloads about 440 MB, once:

```toml
[patch.crates-io]
icu_capi = { git = "https://github.com/unicode-org/icu4x", rev = "30120d6a07fc5bb03a6c7647077bd2658b2559de" }
```

**4. Run some JavaScript:**

```rust
use anyengine::{Engine, Value};

fn main() -> Result<(), anyengine::Error> {
    let mut js = Engine::quickjs_ng();
    js.eval("const greet = (name) => `hello ${name}`")?;
    js.eval("console.log(greet('world'))")?; // prints: hello world
    assert_eq!(js.eval("8 + 8")?, Value::Number(16.0));
    Ok(())
}
```

**5. Build it** with `cargo run --release`. The first build downloads the engines and takes a few minutes.

## Engines

| Feature | Constructor | Version | Engine comes as | test262 |
|---|---|---|---|---|
| `v8_google_chrome` | `Engine::v8()` | V8 15.8 | prebuilt library | 98.6% |
| `javascriptcore_apple_safari` | `Engine::javascriptcore()` | WebKit, 19 November 2026 | prebuilt library | 98.3% |
| `spidermonkey_mozilla_firefox` | `Engine::spidermonkey()` | SpiderMonkey 153 | prebuilt library | 98.7% |
| `quickjs_bellard_embedded` | `Engine::quickjs_bellard()` | QuickJS 2026-06-04 | source, 20 s | 81.7% |
| `quickjs_ng_embedded` | `Engine::quickjs_ng()` | QuickJS-ng 0.18 | source, 20 s | 83.1% |
| `libjs_ladybird` | `Engine::libjs()` | LibJS, newest from `libjs-sys` | source, 2 min | 99.2% |

Any combination works, including all six. test262 is the official JavaScript conformance suite. Times are for
a first build on two CPU cores, without downloads.

## What it can and cannot do

* `eval` runs a script and returns the value of its last expression. `eval_with_filename` also takes a file
  name to show in stack traces. `on_console` receives what the script prints.
* Variables and functions stay between calls to the same `Engine`.
* Promises and `async` functions run before `eval` returns.
* There is no `setTimeout`, no `fetch` and no `import`.
* Nothing limits how long a script runs or how much memory it uses, so do not run code you do not trust.

## Work on anyengine

```sh
git clone --recurse-submodules https://github.com/luisfonsivevo/anyengine
cd anyengine
cargo run --release --example eval --all-features -- "8 + 8"   # runs a script in every engine
cargo test --release --all-features                            # about 25 minutes on two cores
```

The test runs checks of the API and all of test262 through every engine. It fails on anything that is not
listed in `tests/all/test262/expected`. To update those lists, run it with `ANYENGINE_BLESS=1`.

Each engine has a crate in `engines/`. `prefix/` puts the name of an engine's feature before every name in
it, so that engines which contain the same libraries do not clash or use each other's.

`cargo clean` does not remove two of the downloads: `~/.cache/rong` (JavaScriptCore) and
`~/.cargo/libjs-cache` (LibJS).

## License

MIT. The engines have their own licenses: V8 is BSD-3-Clause, SpiderMonkey MPL-2.0, JavaScriptCore
LGPL-2.0-or-later and BSD-2-Clause, both QuickJS versions MIT, and LibJS BSD-2-Clause. Statically linking LGPL code puts
conditions on how you distribute your program.
