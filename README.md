# anyengine

[wasm-bindgen](https://wasm-bindgen.github.io/wasm-bindgen/) without WebAssembly. Your program is a normal
native one, and calls JavaScript that runs in V8, JavaScriptCore, SpiderMonkey, QuickJS, QuickJS-ng or LibJS.
Turn on the engines you want, and pick one at runtime.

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

**4. Use JavaScript as you would with wasm-bindgen**, and say which engine to use:

```rust
use anyengine::Engine;
use anyengine::js_sys::Map;
use anyengine::wasm_bindgen::prelude::*;

#[wasm_bindgen(inline_js = "export const greet = (name) => `hello ${name}`")]
extern "C" {
    fn greet(engine: &Engine, name: &str) -> String;
}

fn main() {
    let engine = Engine::quickjs_ng();
    println!("{}", greet(&engine, "world"));

    let sum = JsValue::from(&engine, 2) + JsValue::from(&engine, 3);
    let map = Map::new(&engine); // a real JavaScript `Map`, in the engine
    map.set(&JsValue::from(&engine, "sum"), &sum);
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

## The engine

Every function that isn't a method takes the engine first, in `js_sys` too. When you import one with
`#[wasm_bindgen]`, declare it with `engine: &Engine` as its first parameter. JavaScript doesn't see that. Methods,
which have `this`, don't have it.

A value from JavaScript borrows its engine. Your program doesn't compile if one could be used after its engine
is gone, or on another thread:

```rust
let value = JsValue::from(&engine, 2);
drop(engine); // error: cannot move out of `engine` because it is borrowed
drop(value);
```

To have a type for one in a `struct` or a function, give it a lifetime: `JsValue<'e>`, `Map<'e>`. Any value has
its engine: `value.engine()`.

### Functions that JavaScript calls

A function that you export can have a parameter `&Engine`. JavaScript doesn't see it.

```rust
#[wasm_bindgen]
pub fn pair(engine: &Engine, first: JsValue) -> Array {
    Array::of2(engine, &first, &JsValue::from(engine, "second"))
}
```

So can a callback. JavaScript may keep a callback for as long as the engine exists, so it can't hold a value that
borrows the engine, but it can hold a saved one. Write the types of its parameters in the closure, and `_` in
its type:

```rust
let list = Array::new(&engine).save();
let push = Closure::<dyn FnMut(_, _)>::new(&engine, move |engine: &Engine, value: JsValue| {
    list.get(engine).push(&value);
});
```

### Promises

Promises and tasks only continue in `engine.block_on(..)`, which runs until a promise or future is done, and in
`engine.run_jobs()`, which runs until nothing can continue.

```rust
let page = engine.block_on(load(&engine, "a"));

spawn_local(&engine, async |engine| {
    let page = load(engine, "b").await; // `load` returns a `Promise`
});
engine.run_jobs();
```

## What is the same as wasm-bindgen

anyengine is built from the source of `wasm-bindgen` 0.2.131 and `js-sys` 0.3.108, so their documentation says
what everything does: [the guide](https://wasm-bindgen.github.io/wasm-bindgen/),
[`wasm_bindgen`](https://docs.rs/wasm-bindgen/0.2.131) and [`js_sys`](https://docs.rs/js-sys/0.3.108).

## What else is different

* Using a value in another engine than its own compiles, but panics.
* `JsValue::from(&engine, ..)` replaces the constants, such as `JsValue::NULL`, and conversions with `into()`.
* What you export with `#[wasm_bindgen]` is in the JavaScript global `wasm_bindgen`, and
  `#[wasm_bindgen(start)]` functions run whenever an engine starts.
* If JavaScript throws and neither side catches it, the function that Rust called panics. Declare it with `catch`
  to get a `Result` instead.
* JavaScript gets a copy of a `&[u8]` and other slices. What it writes to a `&mut [u8]` is copied back when it
  returns. `Uint8Array::view` does share memory, except in LibJS, where it is a copy too.
* There is no WebAssembly module, no web page and no worker, and so no `memory()`, `web-sys`, `setTimeout`,
  `fetch` or `link_to!`. `console` prints to stdout.
* Crates that depend on `wasm-bindgen` themselves use the one from crates.io, which does nothing here.
* Nothing limits how long JavaScript runs or how much memory it uses, so do not run code you do not trust.

## Work on anyengine

```sh
git clone --recurse-submodules https://github.com/luisfonsivevo/anyengine
cd anyengine
cargo run --release --example hello --all-features
cargo test --release --all-features                  # about an hour on two cores
```

The test runs checks of the API and all of test262 through every engine. It fails on anything that is not
listed in `tests/all/test262/expected`. To update those lists, run it with `ANYENGINE_BLESS=1`.

`bindgen/` makes `wasm_bindgen` and `js_sys` out of their official source, which cargo downloads.
`bindgen/wasm-bindgen/src/glue.js` is the JavaScript that connects them to an engine, and is the same for all.

Each engine has a crate in `engines/`. `prefix/` puts the name of an engine's feature before every name in
it, so that engines which contain the same libraries do not clash or use each other's.

`cargo clean` does not remove two of the downloads: `~/.cache/rong` (JavaScriptCore) and
`~/.cargo/libjs-cache` (LibJS).

## License

MIT. The engines have their own licenses: V8 is BSD-3-Clause, SpiderMonkey MPL-2.0, JavaScriptCore
LGPL-2.0-or-later and BSD-2-Clause, both QuickJS versions MIT, and LibJS BSD-2-Clause. Statically linking LGPL code puts
conditions on how you distribute your program.
