//! What the official `js-sys` has besides declarations.

use super::*;
use std::iter::{DoubleEndedIterator, ExactSizeIterator, FusedIterator};
use std::mem::MaybeUninit;
use wasm_bindgen::sys::{JsNullable, JsOption};
use wasm_bindgen::JsValue as Raw;

// ---- Arrays.

/// The elements of an [`Array`].
#[derive(Debug, Clone)]
pub struct ArrayIter<'a, 'e, T: JsGeneric = JsValue<'e>> {
	range: Range<u32>,
	array: &'a Array<'e, T>,
}
/// The elements of an [`Array`].
#[derive(Debug, Clone)]
pub struct ArrayIntoIter<'e, T: JsGeneric = JsValue<'e>> {
	range: Range<u32>,
	array: Array<'e, T>,
}

macro_rules! array_iterators {
	($([$($a:lifetime)*] $ty:ty;)*) => {$(
		impl<$($a,)* 'e, T: JsGeneric + Tied<'e>> std::iter::Iterator for $ty {
			type Item = T;
			fn next(&mut self) -> Option<T> {
				self.range.next().map(|i| self.array.get(i))
			}
			fn size_hint(&self) -> (usize, Option<usize>) {
				self.range.size_hint()
			}
			fn nth(&mut self, n: usize) -> Option<T> {
				self.range.nth(n).map(|i| self.array.get(i))
			}
		}
		impl<$($a,)* 'e, T: JsGeneric + Tied<'e>> DoubleEndedIterator for $ty {
			fn next_back(&mut self) -> Option<T> {
				self.range.next_back().map(|i| self.array.get(i))
			}
			fn nth_back(&mut self, n: usize) -> Option<T> {
				self.range.nth_back(n).map(|i| self.array.get(i))
			}
		}
		impl<$($a,)* 'e, T: JsGeneric + Tied<'e>> ExactSizeIterator for $ty {}
		impl<$($a,)* 'e, T: JsGeneric + Tied<'e>> FusedIterator for $ty {}
	)*};
}
array_iterators! {
	['a] ArrayIter<'a, 'e, T>;
	[] ArrayIntoIter<'e, T>;
}

impl<'e, T: JsGeneric + Tied<'e>> Array<'e, T> {
	/// Goes through the elements it has now.
	pub fn iter(&self) -> ArrayIter<'_, 'e, T> {
		ArrayIter {
			range: 0..self.length(),
			array: self,
		}
	}
	/// Makes an array of what `iter` returns.
	pub fn from_iter_typed<A: std::borrow::Borrow<T>>(
		engine: &'e Engine,
		iter: impl IntoIterator<Item = A>,
	) -> Self {
		let array = Array::<T>::new_typed(engine);
		for value in iter {
			array.push(value.borrow());
		}
		array
	}
}
impl<'e> Array<'e> {
	/// Makes an array of what `iter` returns.
	pub fn from_iter<A: AsRef<JsValue<'e>>>(engine: &'e Engine, iter: impl IntoIterator<Item = A>) -> Self {
		let mut array = Array::new(engine);
		array.extend(iter);
		array
	}
}
impl<'e, A: AsRef<JsValue<'e>>> Extend<A> for Array<'e> {
	fn extend<I: IntoIterator<Item = A>>(&mut self, iter: I) {
		for value in iter {
			self.push(value.as_ref());
		}
	}
}
impl<'e, T: JsGeneric + Tied<'e>> IntoIterator for Array<'e, T> {
	type Item = T;
	type IntoIter = ArrayIntoIter<'e, T>;
	fn into_iter(self) -> Self::IntoIter {
		ArrayIntoIter {
			range: 0..self.length(),
			array: self,
		}
	}
}
impl<'a, 'e, T: JsGeneric + Tied<'e>> IntoIterator for &'a Array<'e, T> {
	type Item = T;
	type IntoIter = ArrayIter<'a, 'e, T>;
	fn into_iter(self) -> Self::IntoIter {
		self.iter()
	}
}

impl<T: JsTuple> ArrayTuple<'_, T> {
	#[allow(clippy::len_without_is_empty)]
	pub fn len(&self) -> usize {
		T::ARITY
	}
}

// ---- What the types that the official macro can't work out can also be used as.

macro_rules! upcasts {
	($([$($generics:tt)*] $ty:ty;)*) => {$(
		impl<'e, $($generics)*> UpcastFrom<$ty> for Raw {}
		impl<'e, $($generics)*> UpcastFrom<$ty> for JsOption<Raw> {}
		impl<'e, $($generics)*> UpcastFrom<$ty> for JsNullable<Raw> {}
		impl<'e, $($generics)*> UpcastFrom<$ty> for Object<'e> {}
		impl<'e, $($generics)*, Target: UpcastFrom<$ty>> UpcastFrom<$ty> for Option<Target> {}
		impl<'e, $($generics)*, Target: UpcastFrom<$ty>> UpcastFrom<$ty> for Nullable<Target> {}
	)*};
}
upcasts! {
	[T: JsFunction] Function<'e, T>;
	[T: JsTuple] ArrayTuple<'e, T>;
	[T, E] PromiseWithResolvers<'e, T, E>;
}
impl<'e, T: JsFunction, U: JsFunction + UpcastFrom<T>> UpcastFrom<Function<'e, T>> for Function<'e, U> {}
impl<'e, T: JsTuple, U: JsTuple + UpcastFrom<T>> UpcastFrom<ArrayTuple<'e, T>> for ArrayTuple<'e, U> {}
impl<'e, T, E> UpcastFrom<PromiseWithResolvers<'e, T, E>> for PromiseWithResolvers<'e, T, E> {}

// ---- Things that can be iterated.

macro_rules! iterable {
	($($trait:ident [$($generics:tt)*] $ty:ty => $item:ty;)*) => {$(
		impl<'e, $($generics)*> $trait for $ty {
			type Item = $item;
		}
	)*};
}
iterable! {
	Iterable [T] Array<'e, T> => T;
	Iterable [T: JsTuple] ArrayTuple<'e, T> => JsValue<'e>;
	Iterable [T: FromWasmAbi] Generator<'e, T> => T;
	Iterable [K, V] Map<'e, K, V> => ArrayTuple<'e, (K, V)>;
	Iterable [T] Set<'e, T> => T;
	Iterable [T] Iterator<'e, T> => T;
	AsyncIterable [T: FromWasmAbi] AsyncGenerator<'e, T> => T;
	AsyncIterable [T] AsyncIterator<'e, T> => T;
	AsyncIterable [] JsValue<'e> => JsValue<'e>;
}
impl<T: Iterable> Iterable for &T {
	type Item = T::Item;
}
impl<T: AsyncIterable> AsyncIterable for &T {
	type Item = T::Item;
}

/// What a JavaScript iterator returns, until it is done or throws.
pub struct IntoIter<'e, T = JsValue<'e>> {
	iterator: Iterator<'e, T>,
	done: bool,
}
impl<'e, T: FromWasmAbi + JsGeneric + Tied<'e>> std::iter::Iterator for IntoIter<'e, T> {
	type Item = Result<T, JsValue<'e>>;
	fn next(&mut self) -> Option<Self::Item> {
		if self.done {
			return None;
		}
		let next = self.iterator.next();
		self.done = next.as_ref().map_or(true, |next| next.done());
		match next {
			Ok(_) if self.done => None,
			Ok(next) => Some(Ok(next.value())),
			Err(error) => Some(Err(error)),
		}
	}
}
impl<'e, T: FromWasmAbi + JsGeneric + Tied<'e>> IntoIterator for Iterator<'e, T> {
	type Item = Result<T, JsValue<'e>>;
	type IntoIter = IntoIter<'e, T>;
	fn into_iter(self) -> IntoIter<'e, T> {
		IntoIter {
			iterator: self,
			done: false,
		}
	}
}
/// Iterates over a value as `for of` does, if it can be.
pub fn try_iter<'e>(value: &JsValue<'e>) -> Result<Option<IntoIter<'e>>, JsValue<'e>> {
	let engine = value.engine();
	let symbol = Symbol::iterator(engine);
	let object: &Object = JsCast::unchecked_ref(value);
	let method = Reflect::get_symbol(engine, object, symbol.as_ref())?;
	let Ok(method) = JsCast::dyn_into::<Function>(method) else {
		return Ok(None);
	};
	let iterator = JsCast::dyn_into::<Iterator>(method.call0(value)?);
	Ok(iterator.ok().map(IntoIterator::into_iter))
}

// ---- Objects.

impl<'e> Object<'e> {
	/// The value, if it is an object.
	pub fn try_from<'a>(value: &'a JsValue<'e>) -> Option<&'a Object<'e>> {
		value.is_object().then(|| JsCast::unchecked_ref(value))
	}
}
impl<'e> ErrorOptions<'e> {
	pub fn new(cause: &JsValue<'e>) -> Self {
		let options: Self = JsCast::unchecked_into(Object::<JsValue>::new(cause.engine()));
		options.set_cause(cause);
		options
	}
}
impl<'e> ArrayBufferOptions<'e> {
	pub fn new(engine: &'e Engine, max_byte_length: usize) -> Self {
		let options: Self = JsCast::unchecked_into(Object::<JsValue>::new(engine));
		options.set_max_byte_length(max_byte_length);
		options
	}
}
impl<'e, T: JsGeneric + Tied<'e>> PropertyDescriptor<'e, T> {
	/// An empty one.
	pub fn new(engine: &'e Engine) -> Self {
		JsCast::unchecked_into(Object::<JsValue>::new(engine))
	}
	pub fn new_value(engine: &'e Engine, value: &T) -> Self {
		let descriptor = Self::new(engine);
		descriptor.set_value(value);
		descriptor
	}
}

// ---- Functions.

/// Up to eight arguments, as a tuple of references.
pub trait JsArgs<'e, T: JsFunction> {
	type BindOutput;
	fn apply_call(self, function: &Function<'e, T>, this: &JsValue<'e>) -> Result<T::Ret, JsValue<'e>>;
	fn apply_bind(self, function: &Function<'e, T>, this: &JsValue<'e>) -> Self::BindOutput;
}
impl<'e, Ret: JsGeneric + Tied<'e>, F: JsFunction<Ret = Ret> + Tied<'e>> JsArgs<'e, F> for () {
	type BindOutput = Function<'e, F>;
	fn apply_call(self, function: &Function<'e, F>, this: &JsValue<'e>) -> Result<Ret, JsValue<'e>> {
		function.call0(this)
	}
	fn apply_bind(self, function: &Function<'e, F>, this: &JsValue<'e>) -> Self::BindOutput {
		function.bind0(this)
	}
}
macro_rules! arguments {
	($($trait:ident $output:ident $call:ident $bind:ident [$($A:ident $a:ident)*];)*) => {$(
		impl<'e, Ret: JsGeneric + Tied<'e>, $($A: JsGeneric + Tied<'e>,)* F: $trait<Ret = Ret, $($A = $A),*> + Tied<'e>>
			JsArgs<'e, F> for ($(&$A,)*)
		{
			type BindOutput = Function<'e, F::$output>;
			fn apply_call(self, function: &Function<'e, F>, this: &JsValue<'e>) -> Result<Ret, JsValue<'e>> {
				let ($($a,)*) = self;
				function.$call(this, $($a),*)
			}
			fn apply_bind(self, function: &Function<'e, F>, this: &JsValue<'e>) -> Self::BindOutput {
				let ($($a,)*) = self;
				function.$bind(this, $($a),*)
			}
		}
	)*};
}
arguments! {
	JsFunction1 Bind1 call1 bind1 [Arg1 a];
	JsFunction2 Bind2 call2 bind2 [Arg1 a Arg2 b];
	JsFunction3 Bind3 call3 bind3 [Arg1 a Arg2 b Arg3 c];
	JsFunction4 Bind4 call4 bind4 [Arg1 a Arg2 b Arg3 c Arg4 d];
	JsFunction5 Bind5 call5 bind5 [Arg1 a Arg2 b Arg3 c Arg4 d Arg5 e];
	JsFunction6 Bind6 call6 bind6 [Arg1 a Arg2 b Arg3 c Arg4 d Arg5 e Arg6 f];
	JsFunction7 Bind7 call7 bind7 [Arg1 a Arg2 b Arg3 c Arg4 d Arg5 e Arg6 f Arg7 g];
	JsFunction8 Bind8 call8 bind8 [Arg1 a Arg2 b Arg3 c Arg4 d Arg5 e Arg6 f Arg7 g Arg8 h];
}
impl<'e, T: JsFunction> Function<'e, T> {
	/// Calls it with a tuple of references to its arguments.
	pub fn call<A: JsArgs<'e, T>>(&self, this: &JsValue<'e>, arguments: A) -> Result<T::Ret, JsValue<'e>> {
		arguments.apply_call(self, this)
	}
	/// Binds a tuple of references to its first arguments.
	pub fn bindn<A: JsArgs<'e, T>>(&self, this: &JsValue<'e>, arguments: A) -> A::BindOutput {
		arguments.apply_bind(self, this)
	}
	/// How many parameters its type has.
	#[allow(clippy::len_without_is_empty)]
	pub fn len(&self) -> usize {
		T::ARITY
	}
}

// ---- Numbers, booleans and strings.

mod primitive {
	pub trait Integer: super::ToJs + Copy {}
	pub trait Float: super::ToJs + Copy {}
}

macro_rules! compare_as_js {
	($($ty:ident)*) => {$(
		impl PartialOrd for $ty<'_> {
			fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
				let (a, b): (&JsValue, &JsValue) = (self.as_ref(), other.as_ref());
				if a.lt(b) {
					Some(Ordering::Less)
				} else if a.gt(b) {
					Some(Ordering::Greater)
				} else if a.ge(b) {
					Some(Ordering::Equal)
				} else {
					None
				}
			}
		}
	)*};
}
compare_as_js!(Number BigInt Boolean JsString);
impl Ord for BigInt<'_> {
	fn cmp(&self, other: &Self) -> Ordering {
		self.partial_cmp(other).unwrap()
	}
}
impl Ord for Boolean<'_> {
	fn cmp(&self, other: &Self) -> Ordering {
		self.value_of().cmp(&other.value_of())
	}
}
impl Ord for JsString<'_> {
	fn cmp(&self, other: &Self) -> Ordering {
		self.partial_cmp(other).unwrap()
	}
}

macro_rules! arithmetic {
	($ty:ident: $($op:ident $method:ident)*) => {$(
		impl<'e> $op<&$ty<'e>> for &$ty<'e> {
			type Output = $ty<'e>;
			fn $method(self, other: &$ty<'e>) -> $ty<'e> {
				let (a, b): (&JsValue<'e>, &JsValue<'e>) = (self.as_ref(), other.as_ref());
				JsCast::unchecked_into($op::$method(a, b))
			}
		}
		impl<'e> $op<$ty<'e>> for &$ty<'e> {
			type Output = $ty<'e>;
			fn $method(self, other: $ty<'e>) -> $ty<'e> {
				$op::$method(self, &other)
			}
		}
		impl<'e> $op<&$ty<'e>> for $ty<'e> {
			type Output = $ty<'e>;
			fn $method(self, other: &$ty<'e>) -> $ty<'e> {
				$op::$method(&self, other)
			}
		}
		impl<'e> $op<$ty<'e>> for $ty<'e> {
			type Output = $ty<'e>;
			fn $method(self, other: $ty<'e>) -> $ty<'e> {
				$op::$method(&self, &other)
			}
		}
	)*
		impl<'e> Neg for &$ty<'e> {
			type Output = $ty<'e>;
			fn neg(self) -> $ty<'e> {
				let value: &JsValue<'e> = self.as_ref();
				JsCast::unchecked_into(-value)
			}
		}
		impl<'e> Neg for $ty<'e> {
			type Output = $ty<'e>;
			fn neg(self) -> $ty<'e> {
				-&self
			}
		}
		impl<'e> $ty<'e> {
			/// `self ** other`
			pub fn pow(&self, other: &Self) -> Self {
				let (a, b): (&JsValue<'e>, &JsValue<'e>) = (self.as_ref(), other.as_ref());
				JsCast::unchecked_into(a.pow(b))
			}
		}
	};
}
arithmetic!(Number: Add add Sub sub Mul mul Div div Rem rem BitAnd bitand BitOr bitor BitXor bitxor Shl shl Shr shr);
arithmetic!(BigInt: Add add Sub sub Mul mul Div div Rem rem BitAnd bitand BitOr bitor BitXor bitxor Shl shl Shr shr);

macro_rules! small {
	($($ty:ident)*) => {$(
		impl primitive::Float for $ty {}
		impl PartialEq<$ty> for Number<'_> {
			fn eq(&self, other: &$ty) -> bool {
				self.value_of() == f64::from(*other)
			}
		}
		impl UpcastFrom<$ty> for Number<'_> {}
	)*};
}
small!(i8 u8 i16 u16 i32 u32 f32 f64);
impl<'e> Number<'e> {
	pub const EPSILON: f64 = f64::EPSILON;
	pub const MAX_SAFE_INTEGER: f64 = 9007199254740991.0;
	pub const MAX_VALUE: f64 = f64::MAX;
	pub const MIN_SAFE_INTEGER: f64 = -9007199254740991.0;
	pub const MIN_VALUE: f64 = 5E-324;
	pub const NAN: f64 = f64::NAN;
	pub const NEGATIVE_INFINITY: f64 = f64::NEG_INFINITY;
	pub const POSITIVE_INFINITY: f64 = f64::INFINITY;

	/// Makes one of a number type that has no more precision than `f64`.
	pub fn from(engine: &'e Engine, value: impl primitive::Float) -> Self {
		JsCast::unchecked_into(JsValue::from(engine, value))
	}
	/// `self >>> other`
	pub fn unsigned_shr(&self, other: &Self) -> u32 {
		let (a, b): (&JsValue<'e>, &JsValue<'e>) = (self.as_ref(), other.as_ref());
		a.unsigned_shr(b)
	}
}
impl std::convert::From<&Number<'_>> for f64 {
	fn from(n: &Number<'_>) -> f64 {
		n.value_of()
	}
}
impl std::convert::From<Number<'_>> for f64 {
	fn from(n: Number<'_>) -> f64 {
		n.value_of()
	}
}
impl fmt::Debug for Number<'_> {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		fmt::Debug::fmt(&self.value_of(), f)
	}
}
impl fmt::Display for Number<'_> {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		fmt::Display::fmt(&self.value_of(), f)
	}
}

macro_rules! integers {
	($($ty:ident)*) => {$(
		impl primitive::Integer for $ty {}
		impl PartialEq<$ty> for BigInt<'_> {
			fn eq(&self, other: &$ty) -> bool {
				let value: &JsValue = self.as_ref();
				*self == BigInt::from(value.engine(), *other)
			}
		}
	)*};
}
integers!(i8 u8 i16 u16 i32 u32 i64 u64 i128 u128 isize usize);
macro_rules! from_bigint {
	($($ty:ident)*) => {$(
		impl<'e> TryFrom<BigInt<'e>> for $ty {
			type Error = BigInt<'e>;
			fn try_from(value: BigInt<'e>) -> Result<Self, BigInt<'e>> {
				let value: JsValue<'e> = value.into();
				<$ty>::try_from(value).map_err(JsCast::unchecked_into)
			}
		}
	)*};
}
from_bigint!(i64 u64 i128 u128);
impl<'e> BigInt<'e> {
	/// `BigInt(value)`
	pub fn new(value: &JsValue<'e>) -> Result<Self, Error<'e>> {
		new_bigint(value.engine(), value)
	}
	/// Makes one of an integer.
	pub fn from(engine: &'e Engine, value: impl primitive::Integer) -> Self {
		new_bigint_unchecked(engine, &JsValue::from(engine, value))
	}
	/// `self / other`, unless that throws.
	pub fn checked_div(&self, other: &Self) -> Result<Self, RangeError<'e>> {
		let (a, b): (&JsValue<'e>, &JsValue<'e>) = (self.as_ref(), other.as_ref());
		JsCast::dyn_into::<RangeError>(a.checked_div(b)).map_or_else(|n| Ok(JsCast::unchecked_into(n)), Err)
	}
	fn digits(&self, radix: u8) -> (bool, String) {
		let text = std::string::String::from(&self.to_string_unchecked(radix));
		match text.strip_prefix('-') {
			Some(digits) => (false, digits.to_owned()),
			None => (true, text),
		}
	}
}
macro_rules! format_bigint {
	($($trait:ident $radix:literal $prefix:literal;)*) => {$(
		impl fmt::$trait for BigInt<'_> {
			fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
				let (positive, digits) = self.digits($radix);
				f.pad_integral(positive, $prefix, &digits)
			}
		}
	)*};
}
format_bigint! {
	Debug 10 "";
	Display 10 "";
	Binary 2 "0b";
	Octal 8 "0o";
	LowerHex 16 "0x";
}
impl fmt::UpperHex for BigInt<'_> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		let (positive, digits) = self.digits(16);
		f.pad_integral(positive, "0x", &digits.to_uppercase())
	}
}
impl PartialEq<Number<'_>> for BigInt<'_> {
	fn eq(&self, other: &Number<'_>) -> bool {
		let (a, b): (&JsValue, &JsValue) = (self.as_ref(), other.as_ref());
		a.loose_eq(b)
	}
}
impl PartialEq<BigInt<'_>> for Number<'_> {
	fn eq(&self, other: &BigInt<'_>) -> bool {
		other == self
	}
}
impl<'e> Not for &BigInt<'e> {
	type Output = BigInt<'e>;
	fn not(self) -> BigInt<'e> {
		let value: &JsValue<'e> = self.as_ref();
		JsCast::unchecked_into(value.bit_not())
	}
}

impl<'e> Boolean<'e> {
	pub fn from(engine: &'e Engine, value: bool) -> Self {
		JsCast::unchecked_into(JsValue::from(engine, value))
	}
}
impl std::convert::From<Boolean<'_>> for bool {
	fn from(value: Boolean<'_>) -> bool {
		value.value_of()
	}
}
impl PartialEq<bool> for Boolean<'_> {
	fn eq(&self, other: &bool) -> bool {
		self.value_of() == *other
	}
}
impl fmt::Debug for Boolean<'_> {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		fmt::Debug::fmt(&self.value_of(), f)
	}
}
impl fmt::Display for Boolean<'_> {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		fmt::Display::fmt(&self.value_of(), f)
	}
}
impl UpcastFrom<bool> for Boolean<'_> {}
impl UpcastFrom<String> for JsString<'_> {}
impl UpcastFrom<&str> for JsString<'_> {}
impl UpcastFrom<char> for JsString<'_> {}

impl<'e> JsString<'e> {
	pub fn from(engine: &'e Engine, text: &str) -> Self {
		JsCast::unchecked_into(JsValue::from(engine, text))
	}
	/// Whether it has no surrogates that aren't in pairs. Those can't be converted to Rust.
	pub fn is_valid_utf16(&self) -> bool {
		char::decode_utf16(self.iter()).all(|c| c.is_ok())
	}
	/// Its UTF-16 code units.
	pub fn iter(&self) -> impl ExactSizeIterator<Item = u16> + DoubleEndedIterator<Item = u16> + '_ {
		(0..self.length()).map(move |i| self.char_code_at(i) as u16)
	}
	/// Its character, if it has exactly one.
	pub fn as_char(&self) -> Option<char> {
		if self.length() > 2 {
			return None;
		}
		let text: Vec<u16> = self.iter().collect();
		let mut chars = char::decode_utf16(text);
		let first = chars.next()?.ok()?;
		chars.next().is_none().then_some(first)
	}
}
impl std::convert::From<&JsString<'_>> for String {
	fn from(text: &JsString<'_>) -> String {
		let value: &JsValue = text.as_ref();
		value.as_string().expect("a `JsString` is a string")
	}
}
impl std::convert::From<JsString<'_>> for String {
	fn from(text: JsString<'_>) -> String {
		std::convert::From::from(&text)
	}
}
macro_rules! equals_text {
	($($ty:ty),*) => {$(
		impl PartialEq<$ty> for JsString<'_> {
			fn eq(&self, other: &$ty) -> bool {
				let value: &JsValue = self.as_ref();
				*value == **other
			}
		}
	)*};
}
equals_text!(&str, String, &String);
impl PartialEq<str> for JsString<'_> {
	fn eq(&self, other: &str) -> bool {
		*self == other
	}
}
impl fmt::Debug for JsString<'_> {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		fmt::Debug::fmt(&<String as std::convert::From<&JsString>>::from(self), f)
	}
}
impl fmt::Display for JsString<'_> {
	fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
		fmt::Display::fmt(&<String as std::convert::From<&JsString>>::from(self), f)
	}
}

// ---- Typed arrays.

macro_rules! typed_arrays {
	($($name:ident: $ty:ident,)*) => {$(
		impl TypedArray for $name<'_> {}
		impl<'e> $name<'e> {
			/// Makes one with a copy of these numbers.
			pub fn from(engine: &'e Engine, values: &[$ty]) -> Self {
				Self::new_from_slice(engine, values)
			}
			/// Makes one that shares Rust's memory, except in LibJS, where it is a copy.
			///
			/// # Safety
			///
			/// JavaScript must not use it once this memory is freed or given to something else, nor write to it.
			pub unsafe fn view(engine: &'e Engine, values: &[$ty]) -> Self {
				let _using = Using::engine(engine);
				wasm_bindgen::__rt::wbg_cast(values)
			}
			/// # Safety
			///
			/// Like for [`view`](Self::view), but JavaScript may write to it.
			pub unsafe fn view_mut_raw(engine: &'e Engine, pointer: *mut $ty, length: usize) -> Self {
				Self::view(engine, std::slice::from_raw_parts_mut(pointer, length))
			}
			/// Copies all of its numbers.
			///
			/// # Panics
			///
			/// If the lengths differ.
			pub fn copy_to(&self, to: &mut [$ty]) {
				assert_eq!(self.length() as usize, to.len());
				let value: &JsValue<'e> = self.as_ref();
				$name::copy_to_slice(value.engine(), to, self);
			}
			/// Like [`copy_to`](Self::copy_to).
			pub fn copy_to_uninit<'a>(&self, to: &'a mut [MaybeUninit<$ty>]) -> &'a mut [$ty] {
				to.fill(MaybeUninit::zeroed());
				let to = unsafe { &mut *(to as *mut [MaybeUninit<$ty>] as *mut [$ty]) };
				self.copy_to(to);
				to
			}
			/// Copies numbers into it.
			///
			/// # Panics
			///
			/// If the lengths differ.
			pub fn copy_from(&self, from: &[$ty]) {
				assert_eq!(self.length() as usize, from.len());
				self.copy_from_slice(from);
			}
			pub fn to_vec(&self) -> Vec<$ty> {
				let mut to = vec![Default::default(); self.length() as usize];
				self.copy_to(&mut to);
				to
			}
		}
	)*};
}
typed_arrays! {
	Int8Array: i8,
	Int16Array: i16,
	Int32Array: i32,
	Uint8Array: u8,
	Uint8ClampedArray: u8,
	Uint16Array: u16,
	Uint32Array: u32,
	Float32Array: f32,
	Float64Array: f64,
	BigInt64Array: i64,
	BigUint64Array: u64,
}
impl TypedArray for DataView<'_> {}
impl TypedArray for Float16Array<'_> {}
impl<'e> Float16Array<'e> {
	fn bits(&self) -> Uint16Array<'e> {
		let buffer = self.buffer();
		let value: &JsValue<'e> = self.as_ref();
		Uint16Array::new_with_byte_offset_and_length(
			value.engine(),
			buffer.as_ref(),
			self.byte_offset(),
			self.length(),
		)
	}
	/// Makes one of the bits of 16-bit floating point numbers.
	pub fn new_from_u16_slice(engine: &'e Engine, bits: &[u16]) -> Self {
		let array = Float16Array::new_with_length(engine, bits.len() as u32);
		array.copy_from_u16_slice(bits);
		array
	}
	pub fn copy_to_u16_slice(&self, to: &mut [u16]) {
		self.bits().copy_to(to);
	}
	pub fn copy_from_u16_slice(&self, from: &[u16]) {
		self.bits().copy_from(from);
	}
	pub fn to_u16_vec(&self) -> Vec<u16> {
		self.bits().to_vec()
	}
}

// ---- Promises.

impl<T, E> Promising for Promise<'_, T, E> {
	type Resolution = T;
}
impl<'e, T, E> wasm_bindgen::convert::FromCaughtException for Promise<'e, T, E> {
	fn from_caught_exception(error: Raw) -> Self {
		let error: JsValue<'e> = error.into();
		RawCast::unchecked_into(Raw::from(Promise::reject(error.engine(), &error)))
	}
}
impl<'e, T: Tied<'e>, E: Tied<'e>> PromiseState<'e, T, E> {
	pub fn is_fulfilled(&self) -> bool {
		self.get_status() == "fulfilled"
	}
	pub fn is_rejected(&self) -> bool {
		self.get_status() == "rejected"
	}
}
impl<'e, T: FromWasmAbi<Abi = u32>, E: std::convert::From<Raw>> std::convert::From<Promise<'e, T, E>>
	for JsFuture<'e, T, E>
{
	fn from(promise: Promise<'e, T, E>) -> Self {
		JsFuture::new(promise.as_ref())
	}
}
impl<'e, T: FromWasmAbi<Abi = u32>, E: std::convert::From<Raw>> IntoFuture for Promise<'e, T, E> {
	type Output = Result<T, E>;
	type IntoFuture = JsFuture<'e, T, E>;
	fn into_future(self) -> Self::IntoFuture {
		self.into()
	}
}

/// Starts a task as [`spawn_local`](wasm_bindgen::tied::spawn_local) does, and makes a promise of what it returns.
pub fn future_to_promise<'e, F>(engine: &'e Engine, task: F) -> Promise<'e>
where
	F: for<'x> AsyncFnOnce(&'x Engine) -> Result<JsValue<'x>, JsValue<'x>> + 'static,
{
	let _using = Using::engine(engine);
	let promise = promise_of(async move {
		let engine = unsafe { Engine::current() };
		match task(engine).await {
			Ok(value) => Ok(value.into()),
			Err(error) => Err(error.into()),
		}
	});
	RawCast::unchecked_into(promise)
}
