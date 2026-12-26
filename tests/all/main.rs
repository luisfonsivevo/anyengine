//! One test, in one program that contains every engine. It runs everything through each of them, in the
//! same process: cargo test --release --all-features

mod api;
mod features;
mod test262;

use anyengine::Engine;

const ENGINES: &[(&str, fn() -> Engine)] = &[
	("v8_google_chrome", Engine::v8),
	("javascriptcore_apple_safari", Engine::javascriptcore),
	("spidermonkey_mozilla_firefox", Engine::spidermonkey),
	("quickjs_bellard_embedded", Engine::quickjs_bellard),
	("quickjs_ng_embedded", Engine::quickjs_ng),
	("libjs_ladybird", Engine::libjs),
];

#[test]
fn all_engines() {
	features::check();
	api::check();
	test262::check();
}
