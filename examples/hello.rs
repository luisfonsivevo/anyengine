//! Runs the same Rust and JavaScript in every engine: cargo run --release --example hello --all-features

use anyengine::Engine;
use anyengine::js_sys::{Array, Map, Promise, Reflect};
use anyengine::wasm_bindgen::prelude::*;

#[wasm_bindgen(inline_js = "
	export const greet = (name) => `hello ${name}`;
	export const later = async (counter) => { counter.add(40); return counter; };
")]
extern "C" {
	fn greet(engine: &Engine, name: &str) -> String;
	fn later(engine: &Engine, counter: Counter) -> Promise;
}

#[wasm_bindgen]
extern "C" {
	#[wasm_bindgen(js_namespace = console)]
	fn log(engine: &Engine, value: &JsValue);
}

/// JavaScript sees this as a class.
#[wasm_bindgen]
pub struct Counter {
	total: u32,
}

#[wasm_bindgen]
impl Counter {
	pub fn add(&mut self, n: u32) {
		self.total += n;
	}
	#[wasm_bindgen(getter)]
	pub fn total(&self) -> u32 {
		self.total
	}
}

fn main() {
	let engines: [(&str, fn() -> Engine); _] = [
		#[cfg(feature = "v8_google_chrome")]
		("V8", Engine::v8),
		#[cfg(feature = "javascriptcore_apple_safari")]
		("JavaScriptCore", Engine::javascriptcore),
		#[cfg(feature = "spidermonkey_mozilla_firefox")]
		("SpiderMonkey", Engine::spidermonkey),
		#[cfg(feature = "quickjs_bellard_embedded")]
		("QuickJS", Engine::quickjs_bellard),
		#[cfg(feature = "quickjs_ng_embedded")]
		("QuickJS-ng", Engine::quickjs_ng),
		#[cfg(feature = "libjs_ladybird")]
		("LibJS", Engine::libjs),
	];
	for (name, start) in engines {
		let engine = start();
		println!("{}", greet(&engine, name));

		let sum = JsValue::from(&engine, 2) + JsValue::from(&engine, 3);
		log(&engine, &sum);

		// A `Map` that lives in the engine.
		let map = Map::new(&engine);
		let key = JsValue::from(&engine, "list");
		map.set(&key, &Array::of2(&engine, &sum, &key));
		log(&engine, &map.get(&key));

		let counter = engine.block_on(later(&engine, Counter { total: 2 }));
		log(
			&engine,
			&Reflect::get(&engine, &counter.unwrap(), &JsValue::from(&engine, "total")).unwrap(),
		);
	}
}
