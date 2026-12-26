#![doc = include_str!("../README.md")]

mod value;

pub use value::{Error, Value};

use anyengine_backend::{Backend, Start};
use std::cell::RefCell;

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

/// Links the engine whose feature this is called after, and declares its `start`.
macro_rules! engines {
    ($($feature:literal $engine:ident;)*) => {
        $(#[cfg(feature = $feature)]
        mod $engine {
            anyengine_prefix::prefixed_engine!($engine);
        })*
    };
}

engines! {
	"v8_google_chrome" v8_google_chrome;
	"javascriptcore_apple_safari" javascriptcore_apple_safari;
	"spidermonkey_mozilla_firefox" spidermonkey_mozilla_firefox;
	"quickjs_bellard_embedded" quickjs_bellard_embedded;
	"quickjs_ng_embedded" quickjs_ng_embedded;
	"libjs_ladybird" libjs_ladybird;
}

type Sink = Box<dyn FnMut(&str)>;

thread_local! {
	/// Where `console.*` output goes while an engine on this thread is running.
	static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

const PRELUDE: &str = include_str!("prelude.js");

/// A running JavaScript engine with its own global environment: the standard built-ins plus
/// `console`. State persists between [`eval`](Engine::eval) calls, and separate `Engine`s cannot see
/// each other's globals.
///
/// There is one constructor per engine, and each exists only if its cargo feature is on.
///
/// An `Engine` stays on the thread that created it. Any number can exist at once, of any mix of kinds.
pub struct Engine {
	backend: Box<dyn Backend>,
	console: Option<Sink>,
}

impl Engine {
	/// Google's V8, from Chrome. Needs the feature `v8_google_chrome`.
	#[cfg(feature = "v8_google_chrome")]
	pub fn v8() -> Self {
		Self::with(v8_google_chrome::start)
	}

	/// Apple's JavaScriptCore, from Safari. Needs the feature `javascriptcore_apple_safari`.
	#[cfg(feature = "javascriptcore_apple_safari")]
	pub fn javascriptcore() -> Self {
		Self::with(javascriptcore_apple_safari::start)
	}

	/// Mozilla's SpiderMonkey, from Firefox. Needs the feature `spidermonkey_mozilla_firefox`.
	#[cfg(feature = "spidermonkey_mozilla_firefox")]
	pub fn spidermonkey() -> Self {
		Self::with(spidermonkey_mozilla_firefox::start)
	}

	/// Fabrice Bellard's QuickJS. Needs the feature `quickjs_bellard_embedded`.
	#[cfg(feature = "quickjs_bellard_embedded")]
	pub fn quickjs_bellard() -> Self {
		Self::with(quickjs_bellard_embedded::start)
	}

	/// QuickJS-ng, the community fork of QuickJS. Needs the feature `quickjs_ng_embedded`.
	#[cfg(feature = "quickjs_ng_embedded")]
	pub fn quickjs_ng() -> Self {
		Self::with(quickjs_ng_embedded::start)
	}

	/// Ladybird's LibJS. Needs the feature `libjs_ladybird`.
	#[cfg(feature = "libjs_ladybird")]
	pub fn libjs() -> Self {
		Self::with(libjs_ladybird::start)
	}

	fn with(start: Start) -> Self {
		Engine {
			backend: start(PRELUDE, print),
			console: None,
		}
	}

	/// Sends `console` output to `sink`, one call per message, instead of stdout.
	pub fn on_console(&mut self, sink: impl FnMut(&str) + 'static) {
		self.console = Some(Box::new(sink));
	}

	/// Runs `source` as a script, then any promise jobs it queued, and returns
	/// the script's completion value.
	pub fn eval(&mut self, source: &str) -> Result<Value, Error> {
		self.eval_with_filename(source, "eval.js")
	}

	/// Like [`eval`](Engine::eval), with the file name to show in stack traces.
	pub fn eval_with_filename(&mut self, source: &str, filename: &str) -> Result<Value, Error> {
		/// Puts the previous sink back, even if a callback panics.
		struct Restore<'a>(&'a mut Option<Sink>, Option<Sink>);
		impl Drop for Restore<'_> {
			fn drop(&mut self) {
				*self.0 = SINK.replace(self.1.take());
			}
		}
		let previous = SINK.replace(self.console.take());
		let _restore = Restore(&mut self.console, previous);
		value::decode(&self.backend.eval(source, filename))
	}
}

/// Called by the engine for each `console` message.
unsafe extern "C" fn print(text: *const u8, len: usize) {
	let text = unsafe { std::slice::from_raw_parts(text, len) };
	let text = String::from_utf8_lossy(text);
	// Taken out while it runs, so that a sink may itself use an engine.
	match SINK.take() {
		Some(mut sink) => {
			sink(&text);
			SINK.set(Some(sink));
		}
		None => println!("{text}"),
	}
}
