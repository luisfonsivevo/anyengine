//! What anyengine asks of a JavaScript engine.

/// Receives UTF-8 text.
pub type Print = unsafe extern "C" fn(*const u8, usize);

/// Starts an engine. Defines the global function `__anyengine_print`, evaluates `prelude` and keeps
/// the `encode` function it returns.
pub type Start = fn(prelude: &str, print: Print) -> Box<dyn Backend>;

pub trait Backend {
	/// Runs a script, drains the job queue, and returns `encode(is_error, value)`.
	fn eval(&mut self, source: &str, name: &str) -> String;
}
