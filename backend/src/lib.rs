//! What anyengine asks of a JavaScript engine.
//!
//! Everything about wasm-bindgen is in `glue.js`, which is the same for every engine. An engine only has
//! to run it, and to let it reach Rust.

/// What an engine calls.
#[derive(Clone, Copy)]
pub struct Host {
	/// Runs a Rust function, which finds its arguments in the slots. Never panics.
	pub call: fn(function: i32) -> i32,
	/// Receives the text given to `toUtf8`.
	pub text: fn(&[u8]),
}

/// Starts an engine. `glue` is the source of a function, which is called once with
///
/// - `call(function)`, for [`Host::call`],
/// - `fromUtf8(pointer, length)`, which makes a string,
/// - `toUtf8(string)`, for [`Host::text`],
/// - `read(pointer, length)`, which copies memory to a new `ArrayBuffer`,
/// - `write(pointer, buffer)`, which copies a whole `ArrayBuffer` to memory,
/// - `view(pointer, length)`, which makes an `ArrayBuffer` of that memory itself, or returns `undefined` if
///   the engine can't, and
/// - `slots`, an `ArrayBuffer` of [`SLOTS`] 64-bit numbers.
///
/// It returns the function that [`Backend::enter`] calls.
pub type Start = fn(glue: &str, host: Host) -> Box<dyn Backend>;

pub const SLOTS: usize = 256;

/// Every method can be called again while it is running, by Rust code that JavaScript called.
pub trait Backend {
	/// The memory of `slots`, which stays where it is.
	fn slots(&self) -> *mut u64;
	/// Calls what `glue` returned with a number, and returns whether that worked. It catches all errors of
	/// the code it runs, so this only fails if the engine itself did, such as by running out of stack.
	fn enter(&self, function: i32) -> bool;
	/// Runs a script, then calls what `glue` returned with `COMPLETED` and its value, or `FAILED` and what
	/// it threw.
	fn run(&self, source: &str, name: &str) -> bool;
	/// Runs promise jobs until there are none.
	fn run_jobs(&self);
}

pub const COMPLETED: i32 = -2;
pub const FAILED: i32 = -3;
