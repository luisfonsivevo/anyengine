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
pub const JS_FALSE: JSValue = JSValue(0, 1);
pub const JS_TRUE: JSValue = JSValue(1, 1);
pub const JSCFunctionEnum_JS_CFUNC_generic: c_int = 0;
pub fn JS_IsException(v: JSValue) -> bool {
	v.1 == 6
}

unsafe extern "C" {
	pub fn JS_NewRuntime() -> *mut JSRuntime;
	pub fn JS_FreeRuntime(rt: *mut JSRuntime);
	pub fn JS_NewContext(rt: *mut JSRuntime) -> *mut JSContext;
	pub fn JS_FreeContext(cx: *mut JSContext);
	pub fn JS_GetGlobalObject(cx: *mut JSContext) -> JSValue;
	pub fn JS_SetPropertyStr(cx: *mut JSContext, o: JSValue, name: *const c_char, v: JSValue) -> c_int;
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
