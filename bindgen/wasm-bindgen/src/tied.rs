//! What users of anyengine see of `wasm_bindgen`: values that borrow the engine they are from.
//!
//! The official types know nothing of engines. They are still what everything is made of, but only in here
//! and in the code that `#[wasm_bindgen]` writes.

extern crate std;

use crate as raw;
use crate::__rt::marker::ErasableGeneric;
use crate::closure::{
	IntoWasmClosure, IntoWasmClosureRef, IntoWasmClosureRefMut, ScopedClosure, WasmClosure,
};
use crate::convert::{FromWasmAbi, IntoWasmAbi, OptionIntoWasmAbi, UpcastFrom};
use crate::describe::WasmDescribe;
use crate::native::{Engine, Shared, Using};
use crate::{JsCast as RawCast, JsError, Nullable};
use std::boxed::Box;
use std::cell::{Cell, RefCell};
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::ops::*;
use std::pin::{pin, Pin};
use std::rc::Rc;
use std::string::String;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::Thread;
use std::vec::Vec;

#[wasm_bindgen_macro::wasm_bindgen(wasm_bindgen = crate)]
extern "C" {
	/// Any JavaScript value, in the engine that it borrows.
	#[wasm_bindgen(is_type_of = |_| true, typescript_type = "any", no_upcast, no_deref)]
	pub type JsValue<'e>;
}

#[wasm_bindgen_macro::wasm_bindgen(wasm_bindgen = crate)]
extern "C" {
	/// `undefined`, as a type.
	#[wasm_bindgen(is_type_of = raw::JsValue::is_undefined, typescript_type = "undefined", extends = JsValue::<'e>)]
	pub type Undefined<'e>;

	/// `null`, as a type.
	#[wasm_bindgen(is_type_of = raw::JsValue::is_null, typescript_type = "null", extends = JsValue::<'e>)]
	pub type Null<'e>;
}

/// A type that has no value from an engine whose lifetime isn't `'e`. `#[wasm_bindgen]` implements it.
#[diagnostic::on_unimplemented(
	message = "`{Self}` isn't a type that JavaScript values in this engine can have"
)]
pub trait Tied<'e> {}

/// A type of JavaScript value that also exists for other lifetimes. `#[wasm_bindgen]` implements it.
pub trait Rebind {
	type In<'e>;
}

macro_rules! tied {
	($($ty:ident)*) => {$(
		impl<'e> Tied<'e> for $ty<'e> {}
		impl Rebind for $ty<'_> {
			type In<'e> = $ty<'e>;
		}
	)*};
}
tied!(JsValue Undefined Null);

macro_rules! untied {
	($($ty:ty),*) => {$(
		impl Tied<'_> for $ty {}
		impl Rebind for $ty {
			type In<'e> = $ty;
		}
	)*};
}
untied!(
	(),
	bool,
	char,
	u8,
	u16,
	u32,
	u64,
	u128,
	usize,
	i8,
	i16,
	i32,
	i64,
	i128,
	isize,
	f32,
	f64,
	String,
	JsError
);

impl<'e, T: Tied<'e> + ?Sized> Tied<'e> for &T {}
impl<'e, T: Tied<'e>> Tied<'e> for Option<T> {}
impl<'e, T: Tied<'e>> Tied<'e> for Nullable<T> {}
impl<'e, T: Tied<'e>> Tied<'e> for Vec<T> {}
impl<'e, T: Tied<'e>, E: Tied<'e>> Tied<'e> for Result<T, E> {}
impl<T: Rebind> Rebind for Option<T> {
	type In<'e> = Option<T::In<'e>>;
}
impl<T: Rebind> Rebind for Vec<T> {
	type In<'e> = Vec<T::In<'e>>;
}

macro_rules! tied_signatures {
	($($($A:ident)*;)*) => {$(
		impl<'e, $($A: Tied<'e>,)* R: Tied<'e>> Tied<'e> for fn($($A),*) -> R {}
		impl<'e, $($A: Tied<'e>,)* R: Tied<'e>> Tied<'e> for dyn Fn($($A),*) -> R + 'e {}
		impl<'e, $($A: Tied<'e>,)* R: Tied<'e>> Tied<'e> for dyn FnMut($($A),*) -> R + 'e {}
		impl<$($A: Rebind,)* R: Rebind> Rebind for fn($($A),*) -> R {
			type In<'e> = fn($($A::In<'e>),*) -> R::In<'e>;
		}
	)*};
}
tied_signatures! {
	;
	A;
	A B;
	A B C;
	A B C D;
	A B C D E;
	A B C D E F;
	A B C D E F G;
	A B C D E F G H;
}
macro_rules! tied_tuples {
	($($($A:ident)*;)*) => {$(
		impl<'e, $($A: Tied<'e>),*> Tied<'e> for ($($A,)*) {}
		impl<$($A: Rebind),*> Rebind for ($($A,)*) {
			type In<'e> = ($($A::In<'e>,)*);
		}
	)*};
}
tied_tuples! {
	A;
	A B;
	A B C;
	A B C D;
	A B C D E;
	A B C D E F;
	A B C D E F G;
	A B C D E F G H;
}

/// What [`JsValue::from`] accepts, besides objects of the classes that `#[wasm_bindgen]` exports.
pub trait ToJs {
	#[doc(hidden)]
	fn to_raw(self) -> raw::JsValue;
}

macro_rules! to_js {
	($($ty:ty),*) => {$(
		impl ToJs for $ty {
			#[inline]
			fn to_raw(self) -> raw::JsValue {
				self.into()
			}
		}
	)*};
}
to_js!(
	bool, u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, i128, isize, f32, f64, &str, String, &String,
	JsError
);
impl<T: ToJs> ToJs for Option<T> {
	#[inline]
	fn to_raw(self) -> raw::JsValue {
		self.map_or(raw::JsValue::undefined(), T::to_raw)
	}
}
impl<T: raw::convert::VectorIntoWasmAbi + Rebind> ToJs for Vec<T> {
	#[inline]
	fn to_raw(self) -> raw::JsValue {
		self.into()
	}
}

/// Converts between types of JavaScript values. All that `#[wasm_bindgen]` imports implement it.
pub trait JsCast<'e>: RawCast + Tied<'e> {
	/// Whether this is a `T`.
	fn has_type<T: JsCast<'e>>(&self) -> bool {
		T::is_type_of(&self.on())
	}
	/// Checks that this is a `T`, and if so makes it one.
	fn dyn_into<T: JsCast<'e>>(self) -> Result<T, Self>
	where
		Self: Sized,
	{
		if JsCast::has_type::<T>(&self) {
			Ok(JsCast::unchecked_into(self))
		} else {
			Err(self)
		}
	}
	/// Like [`dyn_into`](JsCast::dyn_into), for a reference.
	fn dyn_ref<T: JsCast<'e>>(&self) -> Option<&T> {
		JsCast::has_type::<T>(self).then(|| JsCast::unchecked_ref(self))
	}
	/// Makes this a `T` without checking. If it isn't one, using it may throw or have odd results.
	fn unchecked_into<T: JsCast<'e>>(self) -> T
	where
		Self: Sized,
	{
		T::unchecked_from_js(self.into())
	}
	/// Like [`unchecked_into`](JsCast::unchecked_into), for a reference.
	fn unchecked_ref<T: JsCast<'e>>(&self) -> &T {
		T::unchecked_from_js_ref(self.as_ref())
	}
	/// Whether this is an instance of `T`, as with `instanceof`.
	fn is_instance_of<T: JsCast<'e>>(&self) -> bool {
		T::instanceof(&self.on())
	}
	/// Something to use this value with after its lifetime, such as in a callback.
	fn save(&self) -> Saved<Self::In<'static>>
	where
		Self: Rebind,
	{
		Saved(Rc::new(self.as_ref().clone()), PhantomData)
	}
	/// The engine that this value is in.
	fn engine(&self) -> &'e Engine {
		// The value borrows it for this long.
		unsafe { Engine::lent(Engine::of(self.as_ref().idx)) }
	}
	#[doc(hidden)]
	fn on(&self) -> On<'_> {
		On(self.as_ref(), Using::value(self.as_ref()))
	}
}
impl<'e, T: RawCast + Tied<'e>> JsCast<'e> for T {}

/// A value, while calls go to its engine.
#[doc(hidden)]
pub struct On<'a>(&'a raw::JsValue, Using);
impl Deref for On<'_> {
	type Target = raw::JsValue;
	fn deref(&self) -> &raw::JsValue {
		self.0
	}
}

/// A JavaScript value that doesn't borrow its engine, made with [`JsCast::save`].
///
/// Callbacks and tasks can run as long as the engine exists, so they can't hold values that borrow it. This is
/// what they hold instead. It is only good for getting the value back, which takes the engine:
///
/// ```ignore
/// let saved = value.save();
/// let callback = Closure::<dyn Fn(_)>::new(&engine, move |engine: &Engine| log(&saved.get(engine)));
/// ```
///
/// Clones are the same value. Dropping it when the engine no longer exists does nothing.
pub struct Saved<T>(Rc<raw::JsValue>, PhantomData<T>);

impl<T> Clone for Saved<T> {
	fn clone(&self) -> Self {
		Saved(self.0.clone(), PhantomData)
	}
}

impl<T: Rebind> Saved<T> {
	/// The value.
	///
	/// # Panics
	///
	/// If it is from another engine.
	pub fn get<'e>(&self, engine: &'e Engine) -> T::In<'e>
	where
		T::In<'e>: JsCast<'e>,
	{
		assert!(
			engine.owns(&self.0),
			"this value is from another JavaScript engine"
		);
		T::In::<'e>::unchecked_from_js((*self.0).clone())
	}
}

impl<T> fmt::Debug for Saved<T> {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		f.write_str("Saved")
	}
}

macro_rules! ask {
	($($(#[$doc:meta])* $name:ident -> $ty:ty;)*) => {$(
		$(#[$doc])*
		#[inline]
		pub fn $name(&self) -> $ty {
			self.on().$name()
		}
	)*};
}
macro_rules! ask_two {
	($($(#[$doc:meta])* $name:ident -> $ty:ty;)*) => {$(
		$(#[$doc])*
		#[inline]
		pub fn $name(&self, other: &JsValue<'e>) -> $ty {
			self.on().$name(&other.obj).into()
		}
	)*};
}

impl<'e> JsValue<'e> {
	/// Makes a JavaScript value of a number, text, `bool`, `Option`, `Vec`, or object of an exported class.
	#[inline]
	pub fn from(engine: &'e Engine, value: impl ToJs) -> Self {
		let _using = Using::engine(engine);
		value.to_raw().numbered().into()
	}
	#[inline]
	pub fn from_str(engine: &'e Engine, value: &str) -> Self {
		Self::from(engine, value)
	}
	#[inline]
	pub fn from_f64(engine: &'e Engine, value: f64) -> Self {
		Self::from(engine, value)
	}
	#[inline]
	pub fn from_bool(engine: &'e Engine, value: bool) -> Self {
		Self::from(engine, value)
	}
	/// `undefined`.
	#[inline]
	pub fn undefined(engine: &'e Engine) -> Self {
		let _using = Using::engine(engine);
		raw::JsValue::undefined().numbered().into()
	}
	/// `null`.
	#[inline]
	pub fn null(engine: &'e Engine) -> Self {
		let _using = Using::engine(engine);
		raw::JsValue::null().numbered().into()
	}
	/// `Symbol(description)`.
	pub fn symbol(engine: &'e Engine, description: Option<&str>) -> Self {
		let _using = Using::engine(engine);
		raw::JsValue::symbol(description).into()
	}
	/// `BigInt(digits)`.
	pub fn bigint_from_str(engine: &'e Engine, digits: &str) -> Self {
		let _using = Using::engine(engine);
		raw::JsValue::bigint_from_str(digits).into()
	}

	ask! {
		/// The value, if it is a number.
		as_f64 -> Option<f64>;
		/// The value, if it is a string. A surrogate that isn't in a pair becomes U+FFFD.
		as_string -> Option<String>;
		/// The value, if it is a boolean.
		as_bool -> Option<bool>;
		is_string -> bool;
		is_null -> bool;
		is_undefined -> bool;
		is_null_or_undefined -> bool;
		is_symbol -> bool;
		/// Whether it is an object and not `null`. A function doesn't count.
		is_object -> bool;
		is_array -> bool;
		is_function -> bool;
		is_bigint -> bool;
		/// `!!value`
		is_truthy -> bool;
		/// `!value`
		is_falsy -> bool;
		/// `+value`, which throws for some values.
		unchecked_into_f64 -> f64;
	}
	/// `typeof value`
	#[inline]
	pub fn js_typeof(&self) -> Self {
		self.on().js_typeof().into()
	}
	/// `~value`
	#[inline]
	pub fn bit_not(&self) -> Self {
		self.on().bit_not().into()
	}
	ask_two! {
		/// `value in other`
		js_in -> bool;
		/// `value == other`
		loose_eq -> bool;
		/// `value >>> other`
		unsigned_shr -> u32;
		/// `value / other`, or what it throws.
		checked_div -> Self;
		/// `value ** other`
		pow -> Self;
		/// `value < other`
		lt -> bool;
		/// `value <= other`
		le -> bool;
		/// `value >= other`
		ge -> bool;
		/// `value > other`
		gt -> bool;
	}
}

impl Clone for JsValue<'_> {
	#[inline]
	fn clone(&self) -> Self {
		JsValue {
			obj: self.obj.clone(),
			generics: PhantomData,
		}
	}
}
impl Clone for Undefined<'_> {
	fn clone(&self) -> Self {
		RawCast::unchecked_into(raw::JsValue::from(self.obj.clone()))
	}
}
impl Clone for Null<'_> {
	fn clone(&self) -> Self {
		RawCast::unchecked_into(raw::JsValue::from(self.obj.clone()))
	}
}

impl fmt::Debug for JsValue<'_> {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		fmt::Debug::fmt(&*self.on(), f)
	}
}

/// `===`
impl PartialEq for JsValue<'_> {
	#[inline]
	fn eq(&self, other: &Self) -> bool {
		*self.on() == other.obj
	}
}

macro_rules! equals {
	($($ty:ty),*) => {$(
		impl PartialEq<$ty> for JsValue<'_> {
			#[inline]
			fn eq(&self, other: &$ty) -> bool {
				*self.on() == *other
			}
		}
	)*};
}
equals!(
	bool, str, &str, String, &String, u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, i128, isize, f32,
	f64
);

macro_rules! operators {
	($($op:ident $method:ident)*) => {$(
		impl<'e> $op<&JsValue<'e>> for &JsValue<'e> {
			type Output = JsValue<'e>;
			#[inline]
			fn $method(self, other: &JsValue<'e>) -> JsValue<'e> {
				$op::$method(&*self.on(), &other.obj).into()
			}
		}
		impl<'e> $op<JsValue<'e>> for &JsValue<'e> {
			type Output = JsValue<'e>;
			#[inline]
			fn $method(self, other: JsValue<'e>) -> JsValue<'e> {
				$op::$method(self, &other)
			}
		}
		impl<'e> $op<&JsValue<'e>> for JsValue<'e> {
			type Output = JsValue<'e>;
			#[inline]
			fn $method(self, other: &JsValue<'e>) -> JsValue<'e> {
				$op::$method(&self, other)
			}
		}
		impl<'e> $op<JsValue<'e>> for JsValue<'e> {
			type Output = JsValue<'e>;
			#[inline]
			fn $method(self, other: JsValue<'e>) -> JsValue<'e> {
				$op::$method(&self, &other)
			}
		}
	)*};
}
operators! {
	Add add Sub sub Mul mul Div div Rem rem BitAnd bitand BitOr bitor BitXor bitxor Shl shl Shr shr
}
impl<'e> Neg for &JsValue<'e> {
	type Output = JsValue<'e>;
	#[inline]
	fn neg(self) -> JsValue<'e> {
		(-&*self.on()).into()
	}
}
impl<'e> Neg for JsValue<'e> {
	type Output = JsValue<'e>;
	#[inline]
	fn neg(self) -> JsValue<'e> {
		-&self
	}
}
impl Not for &JsValue<'_> {
	type Output = bool;
	#[inline]
	fn not(self) -> bool {
		self.is_falsy()
	}
}
impl Not for JsValue<'_> {
	type Output = bool;
	#[inline]
	fn not(self) -> bool {
		self.is_falsy()
	}
}

impl<'e, T: UpcastFrom<raw::JsValue>> UpcastFrom<JsValue<'e>> for T {}
impl UpcastFrom<raw::JsValue> for JsValue<'_> {}
impl<'e, T: JsCast<'e>> std::convert::From<&T> for JsValue<'e> {
	#[inline]
	fn from(value: &T) -> Self {
		value.as_ref().clone().into()
	}
}
impl std::convert::From<JsValue<'_>> for Result<raw::JsValue, ()> {
	fn from(value: JsValue<'_>) -> Self {
		Ok(value.obj)
	}
}

/// Conversions of values that aren't kept as they are.
pub trait TryFromJsValue: Sized {
	/// Takes an object of an exported class out of the value, or copies a number or text. If it isn't one,
	/// this returns the value.
	fn try_from_js_value(value: JsValue<'_>) -> Result<Self, JsValue<'_>>;
}
impl<T: raw::convert::TryFromJsValue + 'static> TryFromJsValue for T {
	fn try_from_js_value(value: JsValue<'_>) -> Result<Self, JsValue<'_>> {
		let _using = Using::value(&value.obj);
		T::try_from_js_value(value.obj).map_err(Into::into)
	}
}

macro_rules! try_from {
	($($ty:ty),*) => {$(
		impl<'e> TryFrom<JsValue<'e>> for $ty {
			type Error = JsValue<'e>;
			fn try_from(value: JsValue<'e>) -> Result<Self, JsValue<'e>> {
				let _using = Using::value(&value.obj);
				<$ty>::try_from(value.obj).map_err(Into::into)
			}
		}
	)*};
}
try_from!(f64, i64, u64, i128, u128, String);

// ---- Callbacks.

/// A function for JavaScript to call, made of a Rust closure. Once this is dropped, calling it throws. To let
/// JavaScript have it for as long as it wants, use [`into_js_value`](Closure::into_js_value) or
/// [`forget`](Closure::forget).
///
/// `T` is a type such as `dyn FnMut(_) -> u32`. Write `_` for the parameters, and their types in the closure:
///
/// ```ignore
/// let callback = Closure::<dyn FnMut(_, _)>::new(&engine, |event: JsValue, count: u32| ..);
/// ```
///
/// If its first parameter is `&Engine`, it gets the engine, which JavaScript doesn't see.
pub struct Closure<'e, T: ?Sized>(ScopedClosure<'static, T>, PhantomData<&'e Engine>);

impl<'e, T: ?Sized + WasmClosure> Closure<'e, T> {
	/// Makes one. `f` can't hold values from JavaScript, but it can hold [`Saved`] ones.
	pub fn new<F: IntoWasmClosure<T> + 'static>(engine: &'e Engine, f: F) -> Self {
		Self::wrap(engine, Box::new(f))
	}
	/// Like [`new`](Closure::new), for a closure that is already in a box.
	pub fn wrap<F: IntoWasmClosure<T> + ?Sized + 'static>(engine: &'e Engine, f: Box<F>) -> Self {
		let _using = Using::engine(engine);
		Closure(ScopedClosure::wrap(f), PhantomData)
	}
	/// Makes one that can be called once.
	pub fn once<F, A, R>(engine: &'e Engine, f: F) -> Self
	where
		F: raw::closure::WasmClosureFnOnce<T, A, R>,
	{
		let _using = Using::engine(engine);
		Closure(ScopedClosure::once(f), PhantomData)
	}
	/// The function, which the JavaScript garbage collector now owns.
	pub fn into_js_value(self) -> JsValue<'e> {
		self.0.into_js_value().into()
	}
	/// Leaves the function to JavaScript.
	pub fn forget(self) {
		drop(self.into_js_value());
	}
	/// The function.
	pub fn as_js_value(&self) -> &JsValue<'e> {
		RawCast::unchecked_from_js_ref(self.0.as_js_value())
	}
}

/// Makes a function for JavaScript to call until this is dropped, of a Rust closure that may borrow things.
impl<'e, T: ?Sized + WasmClosure> Closure<'e, T> {
	/// Runs `f` with a function that calls `closure`. After that, calling it throws.
	pub fn scoped<F, R>(engine: &'e Engine, closure: &mut F, f: impl FnOnce(&JsValue<'e>) -> R) -> R
	where
		F: IntoWasmClosureRefMut<T>,
	{
		let using = Using::engine(engine);
		let scoped = ScopedClosure::borrow_mut(closure);
		drop(using);
		f(RawCast::unchecked_from_js_ref(scoped.as_js_value()))
	}
}

impl<'e, T: ?Sized + WasmClosure> AsRef<JsValue<'e>> for Closure<'e, T> {
	fn as_ref(&self) -> &JsValue<'e> {
		self.as_js_value()
	}
}
impl<'e, T: ?Sized> Deref for Closure<'e, T> {
	type Target = ScopedClosure<'e, T>;
	fn deref(&self) -> &ScopedClosure<'e, T> {
		// Its lifetime is that of what it borrows, which is nothing.
		unsafe { &*(&self.0 as *const ScopedClosure<'static, T> as *const ScopedClosure<'e, T>) }
	}
}
impl<T: ?Sized> fmt::Debug for Closure<'_, T> {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		f.write_str("Closure")
	}
}
impl<T: ?Sized + WasmClosure> WasmDescribe for Closure<'_, T> {
	fn describe() {
		ScopedClosure::<'static, T>::describe();
	}
}
impl<T: ?Sized + WasmClosure> IntoWasmAbi for Closure<'_, T> {
	type Abi = u32;
	fn into_abi(self) -> u32 {
		self.0.into_js_value().into_abi()
	}
}
impl<T: ?Sized + WasmClosure> OptionIntoWasmAbi for Closure<'_, T> {
	fn none() -> u32 {
		0
	}
}
impl<T: ?Sized + WasmClosure> IntoWasmAbi for &Closure<'_, T> {
	type Abi = u32;
	fn into_abi(self) -> u32 {
		self.as_js_value().into_abi()
	}
}
impl<T: ?Sized + WasmClosure> OptionIntoWasmAbi for &Closure<'_, T> {
	fn none() -> u32 {
		0
	}
}
unsafe impl<T: ?Sized + WasmClosure> ErasableGeneric for Closure<'_, T> {
	type Repr = Closure<'static, dyn FnMut()>;
}

// ---- Futures.

type Task = Pin<Box<dyn Future<Output = ()>>>;

/// The tasks of an engine, which run when it runs its jobs.
#[derive(Default)]
pub struct Tasks {
	all: RefCell<Vec<Option<Task>>>,
	woken: Arc<Woken>,
}

/// Which tasks to continue, by number. This can be woken from other threads.
#[derive(Default)]
struct Woken {
	tasks: Mutex<Vec<usize>>,
	/// The thread to wake with it, if that waits.
	waiting: Mutex<Option<Thread>>,
}

struct TaskWaker(usize, Arc<Woken>);
impl Wake for TaskWaker {
	fn wake(self: Arc<Self>) {
		self.1.tasks.lock().unwrap().push(self.0);
		if let Some(thread) = &*self.1.waiting.lock().unwrap() {
			thread.unpark();
		}
	}
}

impl Tasks {
	pub(crate) fn add(&self, task: Task) {
		let mut all = self.all.borrow_mut();
		let number = all.iter().position(Option::is_none).unwrap_or_else(|| {
			all.push(None);
			all.len() - 1
		});
		all[number] = Some(task);
		self.woken.tasks.lock().unwrap().push(number);
	}

	/// Continues the tasks that were woken, and returns whether there were any.
	fn run(&self) -> bool {
		let mut woken = std::mem::take(&mut *self.woken.tasks.lock().unwrap());
		woken.dedup();
		let any = !woken.is_empty();
		for number in woken {
			let Some(mut task) = self.all.borrow_mut().get_mut(number).and_then(Option::take) else {
				continue;
			};
			let waker = Waker::from(Arc::new(TaskWaker(number, self.woken.clone())));
			// Another one that starts meanwhile can't have this number: it has to be free to get it.
			let done = task.as_mut().poll(&mut Context::from_waker(&waker)).is_ready();
			if done {
				continue;
			}
			let mut all = self.all.borrow_mut();
			if all[number].is_none() {
				all[number] = Some(task);
			} else {
				drop(all);
				self.add(task);
			}
		}
		any
	}

	pub(crate) fn clear(&self) {
		let all = self.all.take();
		drop(all);
	}
}

struct Unpark(Thread, std::sync::atomic::AtomicBool);
impl Wake for Unpark {
	fn wake(self: Arc<Self>) {
		self.1.store(true, std::sync::atomic::Ordering::Release);
		self.0.unpark();
	}
}

impl Engine {
	fn owns(&self, value: &raw::JsValue) -> bool {
		self.has(value.idx)
	}

	/// Continues all promises and tasks that can continue, until none can.
	///
	/// Nothing else but [`block_on`](Engine::block_on) does this. It has no effect in a function that this
	/// engine called.
	pub fn run_jobs(&self) {
		if self.is_running() {
			return;
		}
		loop {
			self.run_promise_jobs();
			let _using = Using::engine(self);
			if !self.0.tasks.run() {
				return;
			}
		}
	}

	/// Runs a future or promise, and with it all promises and tasks, until it is done. If it waits for something that
	/// never happens, such as a promise that nothing resolves, this never returns.
	///
	/// ```ignore
	/// let page = engine.block_on(load(&engine))?;
	/// ```
	pub fn block_on<F: std::future::IntoFuture>(&self, future: F) -> F::Output {
		let mut future = pin!(future.into_future());
		let woken = Arc::new(Unpark(std::thread::current(), true.into()));
		let waker = Waker::from(woken.clone());
		*self.0.tasks.woken.waiting.lock().unwrap() = Some(std::thread::current());
		loop {
			if woken.1.swap(false, std::sync::atomic::Ordering::Acquire) {
				if let Poll::Ready(value) = future.as_mut().poll(&mut Context::from_waker(&waker)) {
					self.run_jobs();
					return value;
				}
			}
			self.run_jobs();
			if !woken.1.load(std::sync::atomic::Ordering::Acquire) {
				std::thread::park();
			}
		}
	}
}

/// Starts a task, which runs in [`Engine::run_jobs`] and [`Engine::block_on`]. If the engine is dropped first,
/// the task is dropped with it.
///
/// The task gets the engine, and can hold values from JavaScript. It can't use ones from outside of it, but it
/// can get [`Saved`] ones.
pub fn spawn_local<F>(engine: &Engine, task: F)
where
	F: AsyncFnOnce(&Engine) + 'static,
{
	let shared = Rc::as_ptr(&engine.0);
	engine.0.tasks.add(Box::pin(async move {
		// The engine drops this before itself.
		task(unsafe { Engine::lent(shared) }).await
	}));
}

/// Starts a task in the engine that is running. Only for what `#[wasm_bindgen]` writes.
#[doc(hidden)]
pub fn spawn_raw(task: impl Future<Output = ()> + 'static) {
	raw::native::current_engine().tasks.add(Box::pin(task));
}

#[wasm_bindgen_macro::wasm_bindgen(wasm_bindgen = crate)]
extern "C" {
	type RawPromise;
	#[wasm_bindgen(constructor, js_class = "Promise")]
	fn new(f: &mut dyn FnMut(raw::JsValue, raw::JsValue)) -> RawPromise;
	#[wasm_bindgen(method)]
	fn then(
		this: &RawPromise,
		resolved: &raw::closure::Closure<dyn FnMut(raw::JsValue)>,
		rejected: &raw::closure::Closure<dyn FnMut(raw::JsValue)>,
	) -> raw::JsValue;
	type RawFunction;
	#[wasm_bindgen(method)]
	fn call(this: &RawFunction, on: &raw::JsValue, value: &raw::JsValue);
}

enum State {
	Pending(Option<Waker>),
	Done(Option<Result<raw::JsValue, raw::JsValue>>),
}

/// What a promise will be, as a future.
pub struct JsFuture<'e, T = JsValue<'e>, E = JsValue<'e>> {
	state: Rc<RefCell<State>>,
	callbacks: [Option<raw::closure::Closure<dyn FnMut(raw::JsValue)>>; 2],
	types: PhantomData<(&'e Engine, fn() -> (T, E))>,
}

impl<T, E> JsFuture<'_, T, E> {
	#[doc(hidden)]
	pub fn new(promise: &raw::JsValue) -> Self {
		let _using = Using::value(promise);
		let state = Rc::new(RefCell::new(State::Pending(None)));
		let callback = |wrap: fn(raw::JsValue) -> Result<raw::JsValue, raw::JsValue>| {
			let state = state.clone();
			raw::closure::Closure::<dyn FnMut(raw::JsValue)>::new(move |value| {
				let old = std::mem::replace(&mut *state.borrow_mut(), State::Done(Some(wrap(value))));
				if let State::Pending(Some(waker)) = old {
					waker.wake();
				}
			})
		};
		let callbacks = [callback(Ok), callback(Err)];
		let promise: &RawPromise = RawCast::unchecked_ref(promise);
		drop(promise.then(&callbacks[0], &callbacks[1]));
		JsFuture {
			state,
			callbacks: callbacks.map(Some),
			types: PhantomData,
		}
	}
}

impl<T: FromWasmAbi<Abi = u32>, E: std::convert::From<raw::JsValue>> Future for JsFuture<'_, T, E> {
	type Output = Result<T, E>;
	fn poll(self: Pin<&mut Self>, context: &mut Context) -> Poll<Self::Output> {
		match &mut *self.state.borrow_mut() {
			State::Pending(waker) => {
				*waker = Some(context.waker().clone());
				Poll::Pending
			}
			State::Done(result) => Poll::Ready(
				match result.take().expect("a future is only polled until it is ready") {
					Ok(value) => {
						let _using = Using::value(&value);
						Ok(unsafe { T::from_abi(value.into_abi()) })
					}
					Err(error) => Err(error.into()),
				},
			),
		}
	}
}

impl<T, E> Drop for JsFuture<'_, T, E> {
	fn drop(&mut self) {
		// The promise may still call them, so JavaScript has to be what frees them.
		for callback in &mut self.callbacks {
			if let Some(callback) = callback.take() {
				drop(callback.into_js_value());
			}
		}
	}
}

/// Makes a promise of a future, for the engine that is running. Only for what `#[wasm_bindgen]` writes.
#[doc(hidden)]
pub fn promise_of(
	future: impl Future<Output = Result<raw::JsValue, raw::JsValue>> + 'static,
) -> raw::JsValue {
	let mut future = Some(future);
	RawPromise::new(&mut |resolve, reject| {
		let future = future.take().unwrap();
		spawn_raw(async move {
			let (f, value) = match future.await {
				Ok(value) => (resolve, value),
				Err(value) => (reject, value),
			};
			let on = raw::JsValue::undefined();
			RawCast::unchecked_ref::<RawFunction>(&f).call(&on, &value);
		});
	})
	.into()
}
