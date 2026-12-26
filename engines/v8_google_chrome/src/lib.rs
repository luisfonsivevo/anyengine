//! V8, through the `v8` crate.

use anyengine_backend::{Backend, Print};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Once;

thread_local! {
	// V8 requires isolates to be dropped in reverse order of creation, so engines on
	// a thread share one isolate and get a separate context each.
	static ISOLATE: RefCell<Weak<RefCell<v8::OwnedIsolate>>> = const { RefCell::new(Weak::new()) };
	static PRINT: Cell<Option<Print>> = const { Cell::new(None) };
}

fn isolate() -> Rc<RefCell<v8::OwnedIsolate>> {
	static INIT: Once = Once::new();
	INIT.call_once(|| {
		v8::V8::initialize_platform(v8::new_default_platform(0, false).make_shared());
		v8::V8::initialize();
	});
	ISOLATE.with_borrow_mut(|shared| {
		shared.upgrade().unwrap_or_else(|| {
			let mut isolate = v8::Isolate::new(Default::default());
			isolate.set_microtasks_policy(v8::MicrotasksPolicy::Explicit);
			let isolate = Rc::new(RefCell::new(isolate));
			*shared = Rc::downgrade(&isolate);
			isolate
		})
	})
}

fn print(s: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
	let text = args.get(0).to_rust_string_lossy(s);
	if let Some(print) = PRINT.get() {
		unsafe { print(text.as_ptr(), text.len()) }
	}
}

pub struct Selected {
	// Declared first, so dropped before the isolate they belong to.
	context: v8::Global<v8::Context>,
	encode: v8::Global<v8::Function>,
	isolate: Rc<RefCell<v8::OwnedIsolate>>,
}

impl Selected {
	pub fn new(prelude: &str, print_fn: Print) -> Self {
		PRINT.set(Some(print_fn));
		let shared = isolate();
		let (context, encode) = {
			let isolate = &mut *shared.borrow_mut();
			v8::scope!(let hs, isolate);
			let cx = v8::Context::new(hs, Default::default());
			let s = &mut v8::ContextScope::new(hs, cx);
			let key = v8::String::new(s, "__anyengine_print").unwrap();
			let function = v8::Function::new(s, print).unwrap();
			cx.global(s).set(s, key.into(), function.into());
			let source = v8::String::new(s, prelude).unwrap();
			let encode = v8::Script::compile(s, source, None).and_then(|script| script.run(s));
			let encode: v8::Local<v8::Function> =
				encode.expect("anyengine prelude failed").try_into().unwrap();
			(v8::Global::new(s, cx), v8::Global::new(s, encode))
		};
		Selected {
			context,
			encode,
			isolate: shared,
		}
	}
}

impl Backend for Selected {
	fn eval(&mut self, source: &str, name: &str) -> String {
		let isolate = &mut *self.isolate.borrow_mut();
		v8::scope!(let hs, isolate);
		let cx = v8::Local::new(hs, &self.context);
		let s = &mut v8::ContextScope::new(hs, cx);
		v8::tc_scope!(let s, s);

		let name = v8::String::new(s, name).unwrap();
		let origin = v8::ScriptOrigin::new(s, name.into(), 0, 0, false, 0, None, false, false, false, None);
		let value = v8::String::new(s, source)
			.and_then(|source| v8::Script::compile(s, source, Some(&origin)))
			.and_then(|script| script.run(s));
		let failed = value.is_none();
		let value = value
			.or_else(|| s.exception())
			.unwrap_or_else(|| v8::undefined(s).into());
		s.reset();
		s.perform_microtask_checkpoint();
		let args = [v8::Boolean::new(s, failed).into(), value];
		let this = v8::undefined(s).into();
		match v8::Local::new(s, &self.encode).call(s, this, &args) {
			Some(text) => text.to_rust_string_lossy(s),
			None => "eError\0\0could not describe the result".into(),
		}
	}
}

#[unsafe(no_mangle)]
fn engine_start(prelude: &str, print: Print) -> Box<dyn Backend> {
	Box::new(Selected::new(prelude, print))
}
