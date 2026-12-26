use std::fmt;

/// A JavaScript value, copied out of the engine.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Value {
	Undefined,
	Null,
	Bool(bool),
	Number(f64),
	/// A BigInt, in decimal.
	BigInt(String),
	/// Unpaired surrogates are replaced with U+FFFD.
	String(String),
	/// An object or array, as JSON.
	Json(String),
	/// Anything JSON cannot represent, such as a function, symbol or cyclic object, as text.
	Other(String),
}

impl fmt::Display for Value {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Value::Undefined => f.write_str("undefined"),
			Value::Null => f.write_str("null"),
			Value::Bool(b) => b.fmt(f),
			Value::Number(n) if n.is_infinite() => {
				f.write_str(if *n > 0.0 { "Infinity" } else { "-Infinity" })
			}
			Value::Number(n) => n.fmt(f),
			Value::BigInt(s) | Value::String(s) | Value::Json(s) | Value::Other(s) => f.write_str(s),
		}
	}
}

/// An uncaught JavaScript exception, including syntax errors.
///
/// `name` is the same in every engine. The wording of `message` and `stack` is not.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Error {
	/// The error's class, such as `TypeError`. Empty if the thrown value was not an object.
	pub name: String,
	pub message: String,
	/// The stack trace as the engine formats it. May be empty.
	pub stack: String,
}

impl fmt::Display for Error {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self.name.as_str() {
			"" => write!(f, "uncaught {}", self.message),
			name => write!(f, "{name}: {}", self.message),
		}
	}
}

impl std::error::Error for Error {}

/// Reads the tagged text that `encode` in prelude.js produces.
pub(crate) fn decode(text: &str) -> Result<Value, Error> {
	let mut chars = text.chars();
	let tag = chars.next();
	let rest = chars.as_str();
	Ok(match tag {
		Some('u') => Value::Undefined,
		Some('z') => Value::Null,
		Some('b') => Value::Bool(rest == "true"),
		Some('n') => Value::Number(match rest {
			"Infinity" => f64::INFINITY,
			"-Infinity" => f64::NEG_INFINITY,
			number => number.parse().unwrap_or(f64::NAN),
		}),
		Some('i') => Value::BigInt(rest.into()),
		Some('s') => Value::String(rest.into()),
		Some('j') => Value::Json(rest.into()),
		Some('o') => Value::Other(rest.into()),
		_ => {
			let mut parts = rest.splitn(3, '\0').map(String::from);
			let mut next = || parts.next().unwrap_or_default();
			return Err(Error {
				name: next(),
				stack: next(),
				message: next(),
			});
		}
	})
}
