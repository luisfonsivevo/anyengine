//! Makes this crate out of the source of the official `wasm-bindgen`, with calls to and from JavaScript
//! going to `src/native.rs`.

include!("../official.rs");

const CHANGES: Changes = &[
	(
		"lib.rs",
		&[
			("unsafe { __wbindgen_object_clone_ref(self.idx) }", "crate::native::clone(self.idx)"),
			("__wbindgen_object_drop_ref(self.idx);", "crate::native::drop(self.idx);"),
			// It is for the files of web workers, which there are none of.
			("pub use wasm_bindgen_macro::link_to;", ""),
			// A `static` has a value in each engine.
			(
				"    pub fn with<F, R>(&'static self, f: F) -> R
    where
        F: FnOnce(&T) -> R,
    {",
				"    pub fn with<'e, F, R>(&'static self, engine: &'e crate::native::Engine, f: F) -> R
    where
        T: crate::tied::Rebind,
        F: FnOnce(&T::In<'e>) -> R,
    {
        let _using = crate::native::Using::engine(engine);
        let value: &T = self.__inner;
        // These only differ in a lifetime.
        return f(unsafe { &*(value as *const T as *const T::In<'e>) });
        #[cfg(any())]",
			),
			("    #[no_mangle]\n    pub extern \"C\" fn __wbindgen_skip_interpret_calls() {}", ""),
			// A value is known by its engine's number too, whose bits these are not.
			(".contains(&self.idx)", ".contains(&(self.idx & 0xff_ffff))"),
			("if self.idx >= externref_statics_end()", "if self.idx & 0xff_ffff >= externref_statics_end()"),
			// WebAssembly has no other threads, but a native program does.
			("#[cfg(not(target_feature = \"atomics\"))]\nunsafe impl Send for JsValue {}", ""),
			("#[cfg(not(target_feature = \"atomics\"))]\nunsafe impl Sync for JsValue {}", ""),
			// An error is made where there is no engine to make it in, so it only gets there when it is returned.
			(
				"pub struct JsError {\n    value: JsValue,",
				"pub struct JsError {\n    value: String,",
			),
			("value: __wbindgen_error_new(s),", "value: String::from(s),"),
			("        error.value\n", "        __wbindgen_error_new(&error.value)\n"),
			(
				"pub fn throw_str(s: &str) -> ! {\n",
				"pub fn throw_str(s: &str) -> ! {\n    if !crate::native::called() { panic!(\"{s}\"); }\n",
			),
		],
	),
	(
		"describe.rs",
		&[
			("unsafe { super::__wbindgen_describe(a) }", "crate::native::describe(a)"),
			(
				"describe_generic_import(func: *const (), prims: *const ()) -> *const ()",
				"describe_generic_import(func: *const (), slots: &mut [u64]) -> *const u64",
			),
			(
				"super::__wbindgen_describe_generic_import(func, prims)",
				"crate::native::generic_import(func, slots)",
			),
		],
	),
	(
		"convert/traits.rs",
		&[
			(
				"pub unsafe trait WasmPrimitive: Default {}",
				"pub unsafe trait WasmPrimitive: Default + crate::native::Slot {}",
			),
			// Values borrow their engine here.
			("    + JsCast\n    + 'static\n", "    + JsCast\n"),
			(" + JsCast + 'static>", " + JsCast>"),
		],
	),
	(
		"convert/slices.rs",
		&[(
			"impl crate::__rt::marker::VectorRefIntoWasmAbiSealed for JsError {}

impl VectorRefIntoWasmAbi for JsError {
    #[inline]
    fn slice_into_abi(slice: &[Self]) -> WasmSlice {
        WasmSlice::borrow(slice)
    }
}
",
			"",
		)],
	),
	(
		"convert/impls.rs",
		&[
			("unsafe impl ErasableGeneric for JsError {\n    type Repr = JsValue;", "unsafe impl ErasableGeneric for JsError {\n    type Repr = JsError;"),
			("        self.value.into_abi()\n", "        JsValue::from(self).into_abi()\n"),
			("            value: JsValue::from_abi(js),\n", "            value: alloc::format!(\"{:?}\", JsValue::from_abi(js)),\n"),
			(
				"        let ret = self.idx;\n        mem::forget(self);",
				"        let ret = crate::native::numbered(self.idx);\n        mem::forget(self);",
			),
			("    unsafe fn from_abi(js: u32) -> JsValue {\n        JsValue::_new(js)", "    unsafe fn from_abi(js: u32) -> JsValue {\n        JsValue::_new(crate::native::numbered(js))"),
			("    fn into_abi(self) -> u32 {\n        self.idx\n", "    fn into_abi(self) -> u32 {\n        crate::native::numbered(self.idx)\n"),
			("ManuallyDrop::new(JsValue::_new(js))", "ManuallyDrop::new(JsValue::_new(crate::native::numbered(js)))"),
		],
	),
	(
		"convert/closures.rs",
		&[
			// The official rule takes these two lifetimes for the same. What a callback gets would then have to be
			// `'static`, as that is what the lifetime of the `dyn` is if it isn't written.
			(
				"unsafe impl<'a, $($var,)* R> ErasableGeneric for &'a $($mut)? (dyn $Fn $FnArgs -> R + 'a)",
				"unsafe impl<'a, 'b: 'a, $($var,)* R> ErasableGeneric for &'a $($mut)? (dyn $Fn $FnArgs -> R + 'b)",
			),
			(
				"<R as ErasableGeneric>::Repr + 'a);",
				"<R as ErasableGeneric>::Repr + 'b);",
			),
			(
				"        #[allow(clippy::fn_to_numeric_cast)]\n",
				"        #[allow(non_snake_case)]
        unsafe fn invoke_slots<$($var: $FromWasmAbi,)* R: ReturnWasmAbi, const UNWIND_SAFE: bool>(slots: *mut u64) {
            let mut next = crate::native::reader(slots);
            let (a, b) = (next.read(), next.read());
            $(let ($arg1, $arg2, $arg3, $arg4) = (next.read(), next.read(), next.read(), next.read());)*
            let ret = invoke::<$($var,)* R, UNWIND_SAFE>(a, b, $($arg1, $arg2, $arg3, $arg4,)*);
            crate::native::Ret::put(ret, slots)
        }

",
			),
			(
				"inform(invoke::<$($var,)* R, UNWIND_SAFE> as *const () as usize as u32);",
				"inform(crate::native::function(invoke_slots::<$($var,)* R, UNWIND_SAFE>));",
			),
		],
	),
	(
		"closure.rs",
		&[
			(
				"unsafe extern \"C\" fn __wbindgen_destroy_closure",
				"pub(crate) unsafe extern \"C\" fn __wbindgen_destroy_closure",
			),
			(
				"        self.js._wbg_cb_unref();",
				"        let _using = crate::native::Using::value(self.js.as_ref());\n        self.js._wbg_cb_unref();",
			),
		],
	),
	(
		"rt/mod.rs",
		&[
			("::std::panic::panic_any(err);", "::core::panic!(\"{err:?}\");"),
			(
				"core::ptr::read(crate::describe::describe_generic_import(",
				"crate::native::take(crate::describe::describe_generic_import(",
			),
			(
				"&(prim1, prim2, prim3, prim4) as *const _ as _,",
				"&mut [
                crate::native::Slot::to_bits(prim1),
                crate::native::Slot::to_bits(prim2),
                crate::native::Slot::to_bits(prim3),
                crate::native::Slot::to_bits(prim4),
            ],",
			),
			// The official one has one value per process, and so per engine in it.
			("pub struct LazyCell<T, F = fn() -> T>(ThreadLocalWrapper<Lazy<T, F>>);", "pub use crate::native::LazyCell;"),
			(
				"impl<T, F: FnOnce() -> T> LazyCell<T, F> {
    pub const fn new(init: F) -> LazyCell<T, F> {
        Self(ThreadLocalWrapper(Lazy::new(init)))
    }

    pub fn force(this: &Self) -> &T {
        &this.0 .0
    }
}

impl<T> Deref for LazyCell<T> {
    type Target = T;

    fn deref(&self) -> &T {
        Lazy::force(&self.0 .0)
    }
}
",
				"",
			),
			(
				"static GLOBAL_EXNDATA: ThreadLocalWrapper<Cell<[u32; 2]>> = ThreadLocalWrapper(Cell::new([0; 2]));",
				"static GLOBAL_EXNDATA: ThreadLocalWrapper<crate::native::Caught> = ThreadLocalWrapper(crate::native::Caught);",
			),
		],
	),
];

fn main() {
	println!("cargo::rerun-if-changed=build.rs");
	println!("cargo::rerun-if-changed=../official.rs");
	println!("cargo::rustc-cfg=wbg_diagnostic");
	// Where `prefixed_engine!` puts the engines.
	println!("cargo::rustc-link-search=native={}", out_dir().display());
	let source = source_of(|| {
		wasm_bindgen::memory();
	});
	copy(&source, &out_dir(), "", CHANGES);
	use_own_macros_locally(&out_dir().join("convert/slices.rs"));
}

/// A crate can't use its own exported macros by path if they come from an included file, which all of these
/// do. So this gives it a copy that isn't exported, besides the one that `#[wasm_bindgen]` uses.
fn use_own_macros_locally(file: &Path) {
	const MACRO: &str = "macro_rules! __wbindgen_encoded_sequence {";
	const COVERAGE: &str = "$crate::__wbindgen_coverage!";
	let text = fs::read_to_string(file).unwrap();
	let start = text.find(MACRO).expect("slices.rs has this macro");
	let end = start + text[start..].find("\n}\n").unwrap() + 3;
	let (before, exported, after) = (&text[..start], &text[start..end], &text[end..]);
	let local = exported
		.replace("$crate::__wbindgen_encoded_sequence!", "encoded_sequence!")
		.replace(
			"macro_rules! __wbindgen_encoded_sequence",
			"macro_rules! encoded_sequence",
		)
		.replace(COVERAGE, "coverage!");
	let coverage = "macro_rules! coverage { ($item:item) => { $item }; }\n";
	let after = after
		.replace("crate::__wbindgen_encoded_sequence!", "encoded_sequence!")
		.replace("crate::__wbindgen_coverage!", "coverage!");
	fs::write(file, format!("{before}{exported}{coverage}{local}{after}")).unwrap();
}
