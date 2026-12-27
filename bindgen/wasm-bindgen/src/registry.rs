//! Everything that `#[wasm_bindgen]` has written about this program, which the linker puts into lists, and
//! which goes to glue.js as JSON.

use super::program::*;
use super::{described, function, Function as Callable};
use std::collections::HashMap;
use std::format;
use std::string::String;
use std::sync::OnceLock;
use std::vec::Vec;
use wasm_bindgen_shared as shared;

/// The name of a function, and what describes its signature.
pub struct Describe(pub &'static str, pub unsafe extern "C-unwind" fn());

/// The name of a function that JavaScript can call, and that function.
pub struct Export(pub &'static str, pub Callable);

// So that the lists exist even if they are empty otherwise.
#[used]
#[link_section = "__anyengine_describe"]
static NO_DESCRIBE: Describe = {
	unsafe extern "C-unwind" fn nothing() {}
	Describe("", nothing)
};
#[used]
#[link_section = "__anyengine_exports"]
static NO_EXPORT: Export = {
	unsafe fn nothing(_: *mut u64) {}
	Export("", nothing)
};

/// The things the linker has put into a section.
macro_rules! section {
	($name:literal, $ty:ty) => {{
		extern "C" {
			#[link_name = concat!("__start_", $name)]
			static START: [$ty; 0];
			#[link_name = concat!("__stop_", $name)]
			static STOP: [$ty; 0];
		}
		unsafe {
			let (start, stop) = (&raw const START as *const $ty, &raw const STOP as *const $ty);
			std::slice::from_raw_parts(start, stop.offset_from(start) as usize)
		}
	}};
}

struct Registry {
	programs: Vec<Program<'static>>,
	/// Which program an import is in, and which it is there.
	imports: HashMap<&'static str, (usize, usize)>,
	describe: HashMap<&'static str, &'static Describe>,
	exports: HashMap<&'static str, u32>,
}

fn registry() -> &'static Registry {
	static REGISTRY: OnceLock<Registry> = OnceLock::new();
	REGISTRY.get_or_init(|| {
		let mut programs = Vec::new();
		let mut data: &'static [u8] = section!("__wasm_bindgen_unstable", u8);
		let mut part = |first: bool| {
			if first {
				// There can be zeros between what different `#[wasm_bindgen]`s have written.
				data = &data[data.iter().position(|byte| *byte != 0)?..];
			}
			let (length, rest) = data.split_first_chunk::<4>()?;
			let (part, rest) = rest.split_at(u32::from_le_bytes(*length) as usize);
			data = rest;
			Some(part)
		};
		// Each part with versions, which are always those this was built with, is followed by a program.
		while let (Some(_versions), Some(mut program)) = (part(true), part(false)) {
			programs.push(Program::decode(&mut program));
		}
		let mut imports = HashMap::new();
		for (p, program) in programs.iter().enumerate() {
			for (i, import) in program.imports.iter().enumerate() {
				let symbol = match &import.kind {
					ImportKind::Function(f) => f.shim,
					ImportKind::Static(s) => s.shim,
					ImportKind::String(s) => s.shim,
					ImportKind::Type(t) => t.instanceof_shim,
					ImportKind::Enum(_) | ImportKind::DynamicUnion(_) => continue,
				};
				imports.insert(symbol, (p, i));
			}
		}
		let describe = section!("__anyengine_describe", Describe).iter();
		let exports = section!("__anyengine_exports", Export).iter();
		Registry {
			programs,
			imports,
			describe: describe
				.map(|d| (d.0.strip_prefix("__wbindgen_describe_").unwrap_or(d.0), d))
				.collect(),
			exports: exports.map(|e| (e.0, function(e.1))).collect(),
		}
	})
}

fn description(symbol: &str) -> Option<Vec<u32>> {
	registry()
		.describe
		.get(symbol)
		.map(|d| described(|| unsafe { (d.1)() }))
}

/// Text in JSON.
struct Json(String);

impl Json {
	fn text(&mut self, text: &str) {
		self.0.push('"');
		for c in text.chars() {
			match c {
				'"' | '\\' | '\0'..='\x1f' | '\u{2028}' | '\u{2029}' => {
					self.0 += &format!("\\u{:04x}", c as u32)
				}
				c => self.0.push(c),
			}
		}
		self.0.push('"');
	}

	fn list<T>(&mut self, items: impl IntoIterator<Item = T>, mut each: impl FnMut(&mut Self, T)) {
		self.0.push('[');
		for item in items {
			if !self.0.ends_with('[') {
				self.0.push(',');
			}
			each(self, item);
		}
		self.0.push(']');
	}

	fn texts<S: AsRef<str>>(&mut self, texts: impl IntoIterator<Item = S>) {
		self.list(texts, |json, text| json.text(text.as_ref()));
	}

	fn object(&mut self, f: impl FnOnce(&mut Self)) {
		self.0.push('{');
		f(self);
		self.0.push('}');
	}

	fn key(&mut self, key: &str) -> &mut Self {
		if !self.0.ends_with('{') {
			self.0.push(',');
		}
		self.text(key);
		self.0.push(':');
		self
	}

	fn flag(&mut self, key: &str, value: bool) {
		self.key(key).0 += if value { "true" } else { "false" };
	}

	fn number(&mut self, key: &str, value: u32) {
		self.key(key).0 += &format!("{value}");
	}

	fn words(&mut self, key: &str, words: &[u32]) {
		self.key(key)
			.list(words, |json, word| json.0 += &format!("{word}"));
	}
}

/// How JavaScript finds the thing that an import is about: a module, or none; and a path.
fn write_place(json: &mut Json, program: &Program, import: &Import, name: &str) {
	json.key("crate").text(program.unique_crate_identifier);
	match &import.module {
		Some(ImportModule::Named(module)) => json.key("module").text(module),
		Some(ImportModule::RawNamed(module)) => json.key("raw").text(module),
		Some(ImportModule::Inline(index)) => json.key("inline").text(program.inline_js[*index as usize]),
		None => {}
	}
	let namespace = import.js_namespace.iter().flatten().map(String::as_str);
	json.key("path").texts(namespace.chain([name]));
}

fn write_method(json: &mut Json, method: &MethodKind) {
	let (is_static, kind, field) = match method {
		MethodKind::Constructor => (true, "constructor", None),
		MethodKind::Operation(operation) => {
			let (kind, field) = match operation.kind {
				OperationKind::Regular => ("method", None),
				OperationKind::RegularThis => ("this", None),
				OperationKind::Getter(field) => ("get", Some(field)),
				OperationKind::Setter(field) => ("set", Some(field)),
				OperationKind::IndexingGetter => ("getIndex", None),
				OperationKind::IndexingSetter => ("setIndex", None),
				OperationKind::IndexingDeleter => ("deleteIndex", None),
			};
			(operation.is_static, kind, field)
		}
	};
	json.key("kind").text(kind);
	json.flag("static", is_static);
	if let Some(field) = field {
		json.key("field").text(field);
	}
}

fn write_function_import(json: &mut Json, program: &Program, import: &Import, f: &ImportFunction) {
	let class = f.method.as_ref().map(|method| method.class);
	write_place(json, program, import, class.unwrap_or(f.function.name));
	json.key("name").text(f.function.name);
	json.flag("catch", f.catch);
	json.flag("variadic", f.variadic);
	json.flag("structural", f.structural);
	match &f.method {
		Some(method) => {
			write_method(json, &method.kind);
			let prefixes = program.imports.iter().find_map(|import| match &import.kind {
				ImportKind::Type(t) if t.name == method.class => Some(&t.vendor_prefixes),
				_ => None,
			});
			json.key("prefixes").texts(prefixes.into_iter().flatten());
		}
		None => json.key("kind").text("function"),
	}
}

pub fn describe_import(symbol: &str) -> String {
	let mut json = Json(String::new());
	json.object(|json| {
		let Some(&(p, i)) = registry().imports.get(symbol) else {
			return describe_class_import(json, symbol);
		};
		let program = &registry().programs[p];
		let import = &program.imports[i];
		match &import.kind {
			ImportKind::Function(f) => {
				write_function_import(json, program, import, f);
				let words = description(symbol).expect("each import is described");
				json.words("description", &words);
			}
			ImportKind::Static(s) => {
				write_place(json, program, import, s.name);
				json.key("kind").text("static");
				json.words("type", &description(symbol).expect("each import is described"));
			}
			ImportKind::String(s) => {
				json.key("kind").text("string");
				json.key("string").text(s.string);
			}
			ImportKind::Type(t) => {
				write_place(json, program, import, t.name);
				json.key("kind").text("instanceof");
				json.key("prefixes").texts(&t.vendor_prefixes);
			}
			ImportKind::Enum(_) | ImportKind::DynamicUnion(_) => unreachable!(),
		}
	});
	json.0
}

/// The imports that each exported struct has: conversions to and from `JsValue`.
fn describe_class_import(json: &mut Json, symbol: &str) {
	for program in &registry().programs {
		let hash = shared::crate_hash(program.unique_crate_identifier);
		for class in &program.structs {
			let name = shared::qualified_name(class.js_namespace.as_deref(), class.name);
			let kinds = [
				("wrap", shared::new_function(&name)),
				("class", shared::class_function(&name)),
				("unwrap", shared::unwrap_function(&name)),
			];
			for (kind, function) in kinds {
				if shared::mangled_symbol(&function, hash) == symbol {
					json.key("kind").text(kind);
					json.key("class").text(&class_key(&name, program));
					return;
				}
			}
		}
		for module in &program.linked_modules {
			if module.link_function_name == symbol {
				json.key("kind").text("linkTo");
				json.key("crate").text(program.unique_crate_identifier);
				match &module.module {
					ImportModule::Named(module) => json.key("module").text(module),
					ImportModule::RawNamed(module) => json.key("module").text(module),
					ImportModule::Inline(index) => {
						json.key("source").text(program.inline_js[*index as usize])
					}
				}
				return;
			}
		}
	}
	panic!("`{symbol}` is unknown; the linker has left out what #[wasm_bindgen] wrote about it");
}

/// Two crates can have a class of the same name.
fn class_key(name: &str, program: &Program) -> String {
	format!("{name}\0{}", program.unique_crate_identifier)
}

pub fn describe_generic_import(words: &[u32]) -> String {
	let (length, words) = words.split_first().unwrap();
	let (key, words) = words.split_at(*length as usize);
	let mut json = Json(String::new());
	json.object(|json| {
		if key.is_empty() {
			json.key("kind").text("cast");
		} else {
			let symbol: String = key.iter().map(|c| char::from_u32(*c).unwrap()).collect();
			let (p, i) = registry().imports[&*symbol];
			let program = &registry().programs[p];
			let import = &program.imports[i];
			let ImportKind::Function(f) = &import.kind else {
				unreachable!()
			};
			write_function_import(json, program, import, f);
		}
		json.words("description", words);
	});
	json.0
}

/// Everything JavaScript can use of this program: `[{classes, functions, enums, stringEnums, modules}]`, one
/// for each use of `#[wasm_bindgen]`.
pub fn describe_exports() -> String {
	let registry = registry();
	let mut json = Json(String::new());
	let programs = registry.programs.iter().filter(|program| {
		let string_enum = |import: &Import| matches!(import.kind, ImportKind::Enum(_));
		!(program.structs.is_empty() && program.exports.is_empty() && program.enums.is_empty())
			|| !program.local_modules.is_empty()
			|| program.imports.iter().any(string_enum)
	});
	json.list(programs, |json, program| {
		let hash = shared::crate_hash(program.unique_crate_identifier);
		let exported = |name: &str| {
			registry
				.exports
				.get(&*shared::mangled_symbol(name, hash))
				.copied()
		};
		let description = |name: &str| description(&shared::mangled_symbol(name, hash));
		json.object(|json| {
			json.key("crate").text(program.unique_crate_identifier);
			json.key("path").text(program.module_path);
			json.key("classes").list(&program.structs, |json, class| {
				let name = shared::qualified_name(class.js_namespace.as_deref(), class.name);
				json.object(|json| {
					json.key("name").text(class.name);
					json.key("key").text(&class_key(&name, program));
					json.key("namespace").texts(class.js_namespace.iter().flatten());
					json.flag("inspectable", class.is_inspectable);
					json.flag("private", class.private);
					json.number("free", exported(&shared::free_function(&name)).unwrap());
					if let Some(parent) = class.extends_js_class.or(class.extends) {
						let parent = shared::qualified_name(class.extends_js_namespace.as_deref(), parent);
						json.key("extends").text(&parent);
						json.number(
							"upcast",
							exported(&shared::upcast_function(&name, &parent)).unwrap(),
						);
					}
					json.key("fields").list(&class.fields, |json, field| {
						json.object(|json| {
							json.key("name").text(field.name);
							let getter = shared::struct_field_get(&name, field.name);
							json.number("get", exported(&getter).unwrap());
							json.words("type", &description(&getter).unwrap());
							if !field.readonly {
								json.number(
									"set",
									exported(&shared::struct_field_set(&name, field.name)).unwrap(),
								);
							}
						});
					});
				});
			});
			json.key("functions").list(&program.exports, |json, export| {
				let base = match export.class {
					Some(class) => shared::struct_function_export_name(class, export.function.name),
					None => shared::free_function_export_name(export.function.name),
				};
				let name = match &export.js_namespace {
					Some(namespace) => format!("{}__{base}", namespace.join("__")),
					None => base,
				};
				json.object(|json| {
					json.key("name").text(export.function.name);
					json.key("namespace").texts(export.js_namespace.iter().flatten());
					if let Some(class) = export.class {
						let class = shared::qualified_name(export.js_namespace.as_deref(), class);
						json.key("class").text(&class_key(&class, program));
					}
					write_method(json, &export.method_kind);
					json.flag("consumed", export.consumed);
					json.flag("variadic", export.function.variadic);
					json.number("function", exported(&name).unwrap());
					json.words("description", &description(&name).unwrap());
					let start = match export.start {
						StartKind::None => "no",
						StartKind::Public => "public",
						StartKind::Private => "private",
					};
					json.key("start").text(start);
				});
			});
			json.key("enums").list(&program.enums, |json, e| {
				json.object(|json| {
					json.key("name").text(e.name);
					json.key("namespace").texts(e.js_namespace.iter().flatten());
					json.flag("signed", e.signed);
					json.flag("private", e.private);
					json.key("variants").list(&e.variants, |json, variant| {
						json.object(|json| {
							json.key("name").text(variant.name);
							json.number("value", variant.value);
						});
					});
				});
			});
			let string_enums = program.imports.iter().filter_map(|import| match &import.kind {
				ImportKind::Enum(e) => Some(e),
				_ => None,
			});
			json.key("stringEnums").list(string_enums, |json, e| {
				json.object(|json| {
					let name = shared::qualified_name(e.js_namespace.as_deref(), e.name);
					json.key("name").text(&name);
					json.number("module", shared::module_path_hash(program.module_path));
					json.key("values").texts(&e.variant_values);
				});
			});
			json.key("modules").list(&program.local_modules, |json, module| {
				json.object(|json| {
					json.key("name").text(module.identifier);
					json.key("source").text(module.contents);
				});
			});
		});
	});
	json.0
}
