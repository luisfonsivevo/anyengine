//! Takes the declarations of JavaScript's built-ins out of the source of the official `js-sys`.
//!
//! `#[wasm_bindgen]` ties those to an engine. The other code in there doesn't have an engine to give them, so
//! `src/lib.rs` has its own instead.

include!("../official.rs");

use quote::{quote, ToTokens};
use std::fmt::Write;
use syn::Item;

/// Traits that say something about the declared types, and the macros that write them.
const KEEP: &[&str] = &[
	"JsTuple",
	"JsFunction",
	"JsFunction1",
	"JsFunction2",
	"JsFunction3",
	"JsFunction4",
	"JsFunction5",
	"JsFunction6",
	"JsFunction7",
	"JsFunction8",
	"Iterable",
	"AsyncIterable",
	"TypedArray",
	"impl_tuple_traits",
	"impl_parent_traits",
	"impl_fn",
	"primitive_union_sealed",
	"impl_primitive_union_category",
	"primitive_union_category_doc",
	"define_primitive_union_traits",
	"buffer_source_sealed",
	"BufferSourceLike",
	"impl_buffer_source_like",
	"typed_array_like_sealed",
	"typed_array_like",
];

fn main() {
	println!("cargo::rerun-if-changed=build.rs");
	println!("cargo::rerun-if-changed=../official.rs");
	let source = source_of(|| {
		js_sys::Array::new();
	});
	for (from, to) in [("lib.rs", "js_sys.rs"), ("Temporal.rs", "Temporal.rs")] {
		let text = fs::read_to_string(source.join(from)).unwrap();
		let file = syn::parse_file(&text).expect("js-sys is Rust");
		let mut out = String::new();
		take(file.items, &mut out);
		fs::write(out_dir().join(to), out).unwrap();
	}
}

fn take(items: Vec<Item>, out: &mut String) {
	for item in items {
		match item {
			Item::ForeignMod(mut block) => {
				// These would change the official API in ways that it hasn't yet.
				let unstable = |attr: &syn::Attribute| {
					attr.to_token_stream().to_string().replace(' ', "") == "#[cfg(js_sys_unstable_apis)]"
				};
				block.items.retain(|item| match item {
					syn::ForeignItem::Fn(function) => !function.attrs.iter().any(unstable),
					_ => true,
				});
				put(out, block);
			}
			Item::Enum(item) => put(out, item),
			Item::Impl(item) if matches!(&item.trait_, Some((path, _)) if path.is_ident("JsFunction")) => {
				put(out, item)
			}
			Item::Trait(item) if keep(&item.ident) => put(out, item),
			Item::Mod(mut module) => {
				let (attrs, name) = (&module.attrs, &module.ident);
				if keep(name) {
					put(out, module);
				} else if name == "Temporal" {
					put(
						out,
						quote!(#(#attrs)* pub mod #name { include!(concat!(env!("OUT_DIR"), "/Temporal.rs")); }),
					);
				} else if name != "futures" {
					let items = module.content.take().expect("js-sys has no other files").1;
					put(out, quote!(#(#attrs)* pub mod #name));
					out.push_str("{ use super::*;");
					take(items, out);
					out.push('}');
				}
			}
			Item::Macro(item) => {
				let name = match &item.ident {
					Some(ident) => ident.clone(),
					None => item.mac.path.segments.last().unwrap().ident.clone(),
				};
				let mut text = item.to_token_stream().to_string();
				if name == "arrays" {
					if item.ident.is_some() {
						// Only its declarations.
						let start = text.find("impl $ name {").expect("`arrays!` has a known form");
						text.truncate(start);
						text.push_str(") *) ; }");
					}
				} else if name == "impl_buffer_source_like" && item.ident.is_none()
					|| name == "impl_primitive_union_category" && item.ident.is_some()
				{
					text = with_lifetimes(&text);
				} else if name == "typed_array_like" && item.ident.is_some() {
					text = text
						.replace("for $ array { }", "for $ array < '_ > { }")
						.replace("for &$ array { }", "for &$ array < '_ > { }")
						.replace("for $ array {}", "for $ array < '_ > {}")
						.replace("for &$ array {}", "for &$ array < '_ > {}");
				} else if !keep(&name) {
					continue;
				}
				writeln!(out, "{text}").unwrap();
			}
			// The options that JavaScript functions take, which `new` makes an empty object for.
			Item::Impl(item) if item.trait_.is_none() && makes_object(&item) => {
				let ty = &item.self_ty;
				put(
					out,
					quote! {
						impl<'e> #ty<'e> {
							/// An empty object.
							pub fn new(engine: &'e Engine) -> Self {
								JsCast::unchecked_into(Object::<JsValue>::new(engine))
							}
						}
					},
				);
			}
			_ => {}
		}
	}
}

fn put(out: &mut String, item: impl ToTokens) {
	let text = item.to_token_stream().to_string();
	// This is asked about any value, by code that has set the engine to use.
	let text = text
		.replace(
			"is_type_of = Array :: is_array",
			"is_type_of = wasm_bindgen :: JsValue :: is_array",
		)
		.replace(
			"is_type_of = Iterator :: looks_like_iterator",
			"is_type_of = looks_like_iterator",
		);
	// One declaration per line, for error messages.
	writeln!(
		out,
		"{}",
		text.replace(" ; # [", " ;\n# [").replace("\"] # [", "\"]\n# [")
	)
	.unwrap();
}

fn keep(name: &proc_macro2::Ident) -> bool {
	KEEP.iter().any(|kept| name == kept)
}

fn makes_object(item: &syn::ItemImpl) -> bool {
	item.items.iter().any(|item| match item {
		syn::ImplItem::Fn(function) => {
			let body = function.block.to_token_stream().to_string();
			function.sig.ident == "new"
				&& function.sig.inputs.is_empty()
				&& function.sig.generics.params.is_empty()
				&& body.contains("unchecked_into")
				&& body.contains("new ()")
		}
		_ => false,
	})
}

/// Adds a lifetime to each name of a type from JavaScript that a trait is implemented for.
fn with_lifetimes(text: &str) -> String {
	const TYPES: &[&str] = &[
		"BigInt",
		"Boolean",
		"Number",
		"JsString",
		"Symbol",
		"ArrayBuffer",
		"DataView",
	];
	let text = text.replace("(ArrayBuffer", "( ArrayBuffer");
	let words: Vec<String> = text
		.split(' ')
		.map(|word| {
			if TYPES.contains(&word) || word.ends_with("Array") && word != "Array" {
				format!("{word} < '_ >")
			} else {
				word.to_owned()
			}
		})
		.collect();
	words.join(" ")
}
