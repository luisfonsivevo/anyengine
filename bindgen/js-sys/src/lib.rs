//! JavaScript's built-ins, as in the official `js-sys`. See build.rs.
#![allow(warnings)]

extern crate alloc;

use std::cmp::Ordering;
use std::fmt;
use std::future::{Future, IntoFuture};
use std::marker::PhantomData;
use std::ops::*;
use wasm_bindgen::closure::{ScopedClosure, WasmClosure};
use wasm_bindgen::convert::{FromWasmAbi, IntoWasmAbi, Upcast, UpcastFrom};
use wasm_bindgen::native::{Engine, Using};
use wasm_bindgen::prelude::wasm_bindgen;
use wasm_bindgen::sys::Promising;
use wasm_bindgen::tied::{Closure, JsCast, JsValue, Null, Rebind, Tied, ToJs, Undefined};
use wasm_bindgen::{JsCast as RawCast, JsError, JsGeneric, Nullable};

pub use wasm_bindgen::tied::{promise_of, JsFuture};

mod extra;
pub use extra::*;

include!(concat!(env!("OUT_DIR"), "/js_sys.rs"));

/// The global object.
pub fn global(engine: &Engine) -> Object<'_> {
	#[wasm_bindgen]
	extern "C" {
		#[wasm_bindgen(thread_local_v2, js_name = globalThis)]
		static GLOBAL: Object;
	}
	GLOBAL.with(engine, |global| global.clone())
}

macro_rules! tuples {
	($($arity:literal [$($trait:ident)*] [$($T:ident)*] $new:ident [$($get:ident)*];)*) => {$(
		impl<$($T),*> JsTuple for ($($T,)*) {
			const ARITY: usize = $arity;
		}
		impl_parent_traits!([$($T),*] [$($trait)*] [$($T)*]);

		impl<'e, $($T: JsGeneric + Tied<'e>),*> ArrayTuple<'e, ($($T,)*)> {
			/// The values in it.
			pub fn into_tuple(self) -> ($($T,)*) {
				($(self.$get(),)*)
			}
			pub fn new(engine: &'e Engine, $($get: &$T),*) -> Self {
				ArrayTuple::$new(engine, $($get),*)
			}
		}
	)*};
}
tuples! {
	1 [JsTuple1] [T1] new1 [get0];
	2 [JsTuple1 JsTuple2] [T1 T2] new2 [get0 get1];
	3 [JsTuple1 JsTuple2 JsTuple3] [T1 T2 T3] new3 [get0 get1 get2];
	4 [JsTuple1 JsTuple2 JsTuple3 JsTuple4] [T1 T2 T3 T4] new4 [get0 get1 get2 get3];
	5 [JsTuple1 JsTuple2 JsTuple3 JsTuple4 JsTuple5] [T1 T2 T3 T4 T5] new5 [get0 get1 get2 get3 get4];
	6 [JsTuple1 JsTuple2 JsTuple3 JsTuple4 JsTuple5 JsTuple6] [T1 T2 T3 T4 T5 T6] new6 [get0 get1 get2 get3 get4 get5];
	7 [JsTuple1 JsTuple2 JsTuple3 JsTuple4 JsTuple5 JsTuple6 JsTuple7] [T1 T2 T3 T4 T5 T6 T7] new7 [get0 get1 get2 get3 get4 get5 get6];
	8 [JsTuple1 JsTuple2 JsTuple3 JsTuple4 JsTuple5 JsTuple6 JsTuple7 JsTuple8] [T1 T2 T3 T4 T5 T6 T7 T8] new8 [get0 get1 get2 get3 get4 get5 get6 get7];
}

fn looks_like_iterator(value: &wasm_bindgen::JsValue) -> bool {
	#[wasm_bindgen]
	extern "C" {
		type MaybeIterator;
		#[wasm_bindgen(method, getter)]
		fn next(this: &MaybeIterator) -> JsValue;
	}
	value.is_object()
		&& RawCast::unchecked_ref::<MaybeIterator>(value)
			.next()
			.is_function()
}

impl<'e, T> PartialEq for Object<'e, T> {
	/// `Object.is`
	fn eq(&self, other: &Self) -> bool {
		let value: &JsValue<'e> = self.as_ref();
		Object::is(value.engine(), value, other.as_ref())
	}
}
impl<T> Eq for Object<'_, T> {}

macro_rules! errors {
	($($ty:ident)*) => {$(
		/// What JavaScript throws where only this can be thrown.
		impl From<wasm_bindgen::JsValue> for $ty<'_> {
			fn from(value: wasm_bindgen::JsValue) -> Self {
				RawCast::unchecked_into(value)
			}
		}
	)*};
}
errors!(Error AggregateError SuppressedError EvalError RangeError ReferenceError SyntaxError TypeError UriError);
