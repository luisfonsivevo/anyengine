#![doc = include_str!("../README.md")]

pub use ::wasm_bindgen::native::Engine;
/// The macro of [`wasm-bindgen`](https://docs.rs/wasm-bindgen/0.2.131).
pub use ::wasm_bindgen::prelude::wasm_bindgen;

#[cfg(not(any(
	feature = "v8_google_chrome",
	feature = "javascriptcore_apple_safari",
	feature = "spidermonkey_mozilla_firefox",
	feature = "quickjs_bellard_embedded",
	feature = "quickjs_ng_embedded",
	feature = "libjs_ladybird",
)))]
compile_error!(
	"enable at least one engine feature, such as `quickjs_ng_embedded`; see the README for the list"
);

/// [`wasm-bindgen`](https://docs.rs/wasm-bindgen/0.2.131), whose values borrow the engine they are in.
pub mod wasm_bindgen {
	pub use ::wasm_bindgen::closure::{ScopedClosure, WasmClosure};
	pub use ::wasm_bindgen::prelude::wasm_bindgen;
	pub use ::wasm_bindgen::tied::{Closure, JsCast, JsValue, Null, Saved, ToJs, TryFromJsValue, Undefined};
	pub use ::wasm_bindgen::{Clamped, JsError, Nullable, UnwrapThrowExt, throw_str};

	/// What most programs need.
	pub mod prelude {
		pub use super::{Closure, JsCast, JsError, JsValue, Nullable, Saved, UnwrapThrowExt, wasm_bindgen};
		pub use ::wasm_bindgen::prelude::__wasm_bindgen_class_marker;
	}
}

/// [`js-sys`](https://docs.rs/js-sys/0.3.108): JavaScript's built-ins.
///
/// Functions that aren't methods, such as constructors, take the engine first.
#[doc(inline)]
pub use ::js_sys;

/// [`wasm-bindgen-futures`](https://docs.rs/wasm-bindgen-futures/0.4.81): promises as futures, and the other
/// way around.
pub mod wasm_bindgen_futures {
	pub use ::js_sys::{JsFuture, future_to_promise};
	pub use ::wasm_bindgen::tied::spawn_local;
}

/// What `#[wasm_bindgen]` writes uses this.
#[doc(hidden)]
pub mod __private {
	pub use ::js_sys;
	pub use ::wasm_bindgen;
	pub mod wasm_bindgen_futures {
		pub use ::js_sys::JsFuture;
		pub mod js_sys {
			/// What an imported `async fn` returns, before it is made a future with the right lifetime.
			pub type Promise<T = ::wasm_bindgen::tied::JsValue<'static>> = ::js_sys::Promise<'static, T>;
		}
		pub use ::wasm_bindgen::tied::promise_of as future_to_promise;
	}
}
