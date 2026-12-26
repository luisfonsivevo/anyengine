//! The parts of JavaScriptCore's C API that anyengine uses.

pub type Ref = *mut u8; // every JavaScriptCore handle is an opaque pointer
pub type Callback = unsafe extern "C" fn(Ref, Ref, Ref, usize, *const Ref, *mut Ref) -> Ref;

unsafe extern "C" {
	pub fn JSGlobalContextCreate(class: Ref) -> Ref;
	pub fn JSGlobalContextRelease(cx: Ref);
	pub fn JSContextGetGlobalObject(cx: Ref) -> Ref;
	pub fn JSEvaluateScript(cx: Ref, source: Ref, this: Ref, url: Ref, line: i32, exception: *mut Ref)
	-> Ref;
	pub fn JSObjectCallAsFunction(
		cx: Ref,
		f: Ref,
		this: Ref,
		argc: usize,
		argv: *const Ref,
		exception: *mut Ref,
	) -> Ref;
	pub fn JSObjectMakeFunctionWithCallback(cx: Ref, name: Ref, callback: Callback) -> Ref;
	pub fn JSObjectSetProperty(
		cx: Ref,
		object: Ref,
		name: Ref,
		value: Ref,
		attributes: u32,
		exception: *mut Ref,
	);
	pub fn JSValueMakeBoolean(cx: Ref, value: bool) -> Ref;
	pub fn JSValueMakeUndefined(cx: Ref) -> Ref;
	pub fn JSValueProtect(cx: Ref, value: Ref);
	pub fn JSValueUnprotect(cx: Ref, value: Ref);
	pub fn JSValueToStringCopy(cx: Ref, value: Ref, exception: *mut Ref) -> Ref;
	pub fn JSStringCreateWithCharacters(text: *const u16, len: usize) -> Ref;
	pub fn JSStringGetCharactersPtr(text: Ref) -> *const u16;
	pub fn JSStringGetLength(text: Ref) -> usize;
	pub fn JSStringRelease(text: Ref);
}
