//! The parts of the QuickJS C API that anyengine uses.
#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals)]

use std::ffi::{c_char, c_int, c_void};
pub type JSRuntime = c_void;
pub type JSContext = c_void;
pub type JSCFunction = Option<unsafe extern "C" fn(*mut JSContext, JSValue, c_int, *mut JSValue) -> JSValue>;

/// The 64-bit layout of `JSValue`: a payload and a tag.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct JSValue(u64, i64);
pub const JS_UNDEFINED: JSValue = JSValue(0, 3);
pub const JS_EXCEPTION: JSValue = JSValue(0, 6);
pub const JS_TAG_INT: i32 = 0;
pub fn JS_MKVAL(tag: i32, value: i32) -> JSValue {
	JSValue(value as u32 as u64, tag as i64)
}
pub const JSCFunctionEnum_JS_CFUNC_generic: c_int = 0;
pub fn JS_IsException(v: JSValue) -> bool {
	v.1 == 6
}

unsafe extern "C" {
	pub fn JS_NewRuntime() -> *mut JSRuntime;
	pub fn JS_FreeRuntime(rt: *mut JSRuntime);
	pub fn JS_NewContext(rt: *mut JSRuntime) -> *mut JSContext;
	pub fn JS_FreeContext(cx: *mut JSContext);
	pub fn JS_NewCFunction2(
		cx: *mut JSContext,
		f: JSCFunction,
		name: *const c_char,
		len: c_int,
		kind: c_int,
		magic: c_int,
	) -> JSValue;
	pub fn JS_Eval(
		cx: *mut JSContext,
		source: *const c_char,
		len: usize,
		name: *const c_char,
		flags: c_int,
	) -> JSValue;
	pub fn JS_Call(cx: *mut JSContext, f: JSValue, this: JSValue, argc: c_int, argv: *mut JSValue)
	-> JSValue;
	pub fn JS_ToFloat64(cx: *mut JSContext, number: *mut f64, v: JSValue) -> c_int;
	pub fn JS_NewStringLen(cx: *mut JSContext, text: *const c_char, len: usize) -> JSValue;
	pub fn JS_NewArrayBufferCopy(cx: *mut JSContext, data: *const u8, len: usize) -> JSValue;
	pub fn JS_NewArrayBuffer(
		cx: *mut JSContext,
		data: *mut u8,
		len: usize,
		free: Option<unsafe extern "C" fn(*mut JSRuntime, *mut c_void, *mut c_void)>,
		opaque: *mut c_void,
		is_shared: bool,
	) -> JSValue;
	pub fn JS_GetArrayBuffer(cx: *mut JSContext, len: *mut usize, v: JSValue) -> *mut u8;
	pub fn JS_GetException(cx: *mut JSContext) -> JSValue;
	pub fn JS_ExecutePendingJob(rt: *mut JSRuntime, cx: *mut *mut JSContext) -> c_int;
	fn JS_ToCStringLen2(cx: *mut JSContext, len: *mut usize, v: JSValue, cesu8: c_int) -> *const c_char;
	pub fn JS_FreeCString(cx: *mut JSContext, text: *const c_char);
	#[link_name = "anyengine_JS_FreeValue"] // inline in quickjs.h, so exported by anyengine.c
	pub fn JS_FreeValue(cx: *mut JSContext, v: JSValue);
}
pub unsafe fn JS_ToCStringLen(cx: *mut JSContext, len: *mut usize, v: JSValue) -> *const c_char {
	unsafe { JS_ToCStringLen2(cx, len, v, 0) }
}
