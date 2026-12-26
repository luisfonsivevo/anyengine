//! cargo run --example eval --features quickjs_ng_embedded,quickjs_bellard_embedded -- "8 + 8" [feature]
//!
//! Runs the script in every engine this was built with, or only in the one whose feature is named.
use anyengine::{Engine, Value};

const ENGINES: &[(&str, fn() -> Engine)] = &[
	#[cfg(feature = "v8_google_chrome")]
	("v8_google_chrome", Engine::v8),
	#[cfg(feature = "javascriptcore_apple_safari")]
	("javascriptcore_apple_safari", Engine::javascriptcore),
	#[cfg(feature = "spidermonkey_mozilla_firefox")]
	("spidermonkey_mozilla_firefox", Engine::spidermonkey),
	#[cfg(feature = "quickjs_bellard_embedded")]
	("quickjs_bellard_embedded", Engine::quickjs_bellard),
	#[cfg(feature = "quickjs_ng_embedded")]
	("quickjs_ng_embedded", Engine::quickjs_ng),
	#[cfg(feature = "libjs_ladybird")]
	("libjs_ladybird", Engine::libjs),
];

fn main() {
	let mut args = std::env::args().skip(1);
	let source = args.next().unwrap_or_else(|| "console.log(8+8);".into());
	let wanted = args.next();
	for (name, new) in ENGINES
		.iter()
		.filter(|(name, _)| wanted.as_ref().is_none_or(|w| name == w))
	{
		match new().eval(&source) {
			Ok(Value::Undefined) => {}
			Ok(value) => println!("{name}: {value}"),
			Err(error) => println!("{name}: {error}"),
		}
	}
}
