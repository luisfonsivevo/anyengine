//! What `wasm-bindgen-macro-support` writes about a program, and how to read it.

use std::string::String;
use std::vec::Vec;

pub trait Decode: Sized {
	fn decode(data: &mut &'static [u8]) -> Self;
}

fn byte(data: &mut &'static [u8]) -> u8 {
	let (first, rest) = data.split_first().unwrap();
	*data = rest;
	*first
}

impl Decode for bool {
	fn decode(data: &mut &'static [u8]) -> Self {
		byte(data) != 0
	}
}

impl Decode for u32 {
	fn decode(data: &mut &'static [u8]) -> Self {
		let (mut value, mut shift) = (0, 0);
		loop {
			let byte = byte(data);
			value |= ((byte & 0x7f) as u32) << shift;
			if byte & 0x80 == 0 {
				return value;
			}
			shift += 7;
		}
	}
}

impl Decode for &'static str {
	fn decode(data: &mut &'static [u8]) -> Self {
		let length = u32::decode(data) as usize;
		let (text, rest) = data.split_at(length);
		*data = rest;
		std::str::from_utf8(text).unwrap()
	}
}

impl Decode for String {
	fn decode(data: &mut &'static [u8]) -> Self {
		<&str>::decode(data).into()
	}
}

impl<T: Decode> Decode for Vec<T> {
	fn decode(data: &mut &'static [u8]) -> Self {
		(0..u32::decode(data)).map(|_| T::decode(data)).collect()
	}
}

impl<T: Decode> Decode for Option<T> {
	fn decode(data: &mut &'static [u8]) -> Self {
		bool::decode(data).then(|| T::decode(data))
	}
}

type LitOrExpr<'a> = &'a str;

macro_rules! decode {
	() => {};
	(struct $name:ident<'a> { $($field:ident: $ty:ty,)* } $($rest:tt)*) => {
		pub struct $name<'a> { $(pub $field: $ty,)* }
		impl Decode for $name<'static> {
			fn decode(data: &mut &'static [u8]) -> Self {
				$name { $($field: Decode::decode(data),)* }
			}
		}
		decode!($($rest)*);
	};
	(enum $name:ident<'a> { $($variants:tt)* } $($rest:tt)*) => {
		pub enum $name<'a> { $($variants)* }
		impl Decode for $name<'static> {
			fn decode(data: &mut &'static [u8]) -> Self {
				let tag = byte(data);
				decode!(@variants $name data tag (0) $($variants)*)
			}
		}
		decode!($($rest)*);
	};
	(enum $name:ident { $($variants:tt)* } $($rest:tt)*) => {
		pub enum $name { $($variants)* }
		impl Decode for $name {
			fn decode(data: &mut &'static [u8]) -> Self {
				let tag = byte(data);
				decode!(@variants $name data tag (0) $($variants)*)
			}
		}
		decode!($($rest)*);
	};
	(@variants $name:ident $data:ident $tag:ident ($n:expr)) => { unreachable!() };
	(@variants $name:ident $data:ident $tag:ident ($n:expr) $variant:ident, $($rest:tt)*) => {
		if $tag == $n { $name::$variant } else { decode!(@variants $name $data $tag ($n + 1) $($rest)*) }
	};
	(@variants $name:ident $data:ident $tag:ident ($n:expr) $variant:ident($ty:ty), $($rest:tt)*) => {
		if $tag == $n {
			$name::$variant(Decode::decode($data))
		} else {
			decode!(@variants $name $data $tag ($n + 1) $($rest)*)
		}
	};
}

wasm_bindgen_shared::shared_api!(decode);
