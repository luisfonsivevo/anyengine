//! Ties imports and exports to an engine.
//!
//! The official macro gets a declaration in which every type of JavaScript value has the lifetime of the
//! engine, written out. It doesn't get to see the parameter for the engine that each function without a `this`
//! has. That is put back in what it returns.

use crate::group;
use proc_macro2::{Delimiter, Ident, TokenStream, TokenTree};
use quote::{quote, ToTokens};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use syn::visit::Visit;
use syn::visit_mut::{self, VisitMut};
use syn::{parse_quote, ForeignItem, GenericArgument, GenericParam, Lifetime, PathArguments, Type};

/// The types of JavaScript values in `js_sys`.
const JS_SYS: &[&str] = include!(concat!(env!("OUT_DIR"), "/types.rs"));
/// Those in `wasm_bindgen`.
const WASM_BINDGEN: &[&str] = &[
	"JsValue",
	"Undefined",
	"Null",
	"Closure",
	"JsFuture",
	"ScopedClosure",
];
/// Names from `js_sys` that are likely something else if they are written without `js_sys::`.
const COMMON: &[&str] = &["Error", "Duration", "Global", "Tag"];

pub struct Tie {
	root: TokenStream,
	/// The functions that JavaScript has, with their parameter for the engine, which methods don't have.
	imports: HashMap<String, EngineParameter>,
	/// Static methods: the name of the function that one calls, what it is on, its header without the `where`
	/// clause, which the official macro makes, and its body.
	statics: Vec<[TokenStream; 4]>,
	bounds: RefCell<HashMap<String, TokenStream>>,
	/// The types it has, if they are declared in the same place.
	declared: HashSet<String>,
	/// The exported function's name, and everything between that and its body.
	export: Option<(Ident, TokenStream)>,
	/// What to add at the end.
	more: TokenStream,
}

/// `engine: &Engine`, as it was written.
#[derive(Clone)]
struct EngineParameter {
	name: TokenStream,
	lifetime: Option<Lifetime>,
	ty: TokenStream,
}

/// Adds the engine's lifetime to types.
struct Lifetimes<'a> {
	declared: &'a HashSet<String>,
	lifetime: Lifetime,
	/// Whether to also replace the ones that are there.
	all: bool,
	/// Whether the names in `COMMON` are those of `js_sys`.
	common: bool,
	used: bool,
}

impl VisitMut for Lifetimes<'_> {
	fn visit_path_mut(&mut self, path: &mut syn::Path) {
		visit_mut::visit_path_mut(self, path);
		let qualified = path.segments.iter().rev().nth(1).map(|s| s.ident.to_string());
		let last = path.segments.last_mut().unwrap();
		let name = last.ident.to_string();
		let known = match qualified.as_deref() {
			_ if WASM_BINDGEN.contains(&&*name) => true,
			None => {
				self.declared.contains(&name)
					|| JS_SYS.contains(&&*name) && (self.common || !COMMON.contains(&&*name))
			}
			Some("js_sys" | "WebAssembly" | "Intl" | "Temporal") => JS_SYS.contains(&&*name),
			Some(_) => false,
		};
		if !known {
			return;
		}
		let lifetime = &self.lifetime;
		match &mut last.arguments {
			PathArguments::None => last.arguments = PathArguments::AngleBracketed(parse_quote!(<#lifetime>)),
			PathArguments::AngleBracketed(arguments) => {
				if let Some(GenericArgument::Lifetime(given)) = arguments.args.first_mut() {
					self.used |= given.ident == "e";
					if self.all || given.ident == "_" {
						*given = lifetime.clone();
						self.used = true;
					}
					return;
				}
				arguments
					.args
					.insert(0, GenericArgument::Lifetime(lifetime.clone()));
			}
			PathArguments::Parenthesized(_) => return,
		}
		self.used = true;
	}

	fn visit_type_reference_mut(&mut self, ty: &mut syn::TypeReference) {
		// Values borrow the engine for as long as they exist.
		if is_engine(&ty.elem) && (self.all || ty.lifetime.is_none()) {
			ty.lifetime = Some(self.lifetime.clone());
			self.used = true;
		}
		visit_mut::visit_type_reference_mut(self, ty);
	}
}

fn is_engine(ty: &Type) -> bool {
	matches!(ty, Type::Path(path) if path.path.segments.last().is_some_and(|s| s.ident == "Engine"))
}

fn has_attribute(attrs: &[syn::Attribute], name: &str) -> bool {
	fn contains(tokens: TokenStream, name: &str) -> bool {
		tokens
			.into_iter()
			.any(|token| matches!(token, TokenTree::Ident(ident) if ident == name))
	}
	attrs.iter().any(|attr| match &attr.meta {
		syn::Meta::List(list) if attr.path().is_ident("wasm_bindgen") => contains(list.tokens.clone(), name),
		_ => false,
	})
}

fn is_accessor(attrs: &[syn::Attribute]) -> bool {
	has_attribute(attrs, "getter") || has_attribute(attrs, "setter")
}

/// What an argument of `#[wasm_bindgen]` is given as.
fn value_of(attrs: &[syn::Attribute], name: &str) -> Option<TokenStream> {
	attrs.iter().find_map(|attr| match &attr.meta {
		syn::Meta::List(list) if attr.path().is_ident("wasm_bindgen") => {
			crate::split(list.tokens.clone(), ',')
				.into_iter()
				.find_map(|part| match &part[..] {
					[TokenTree::Ident(ident), TokenTree::Punct(_), value @ ..] if ident == name => {
						Some(value.iter().cloned().collect())
					}
					_ => None,
				})
		}
		_ => None,
	})
}

fn name_span(token: &TokenTree) -> proc_macro2::Span {
	token.span()
}

/// Gives the types in `extends = ..` the lifetime, in the form that is also right in an expression.
fn tie_attributes(attrs: &mut [syn::Attribute], lifetimes: &mut Lifetimes) {
	let common = std::mem::replace(&mut lifetimes.common, true);
	for attr in attrs {
		let syn::Meta::List(list) = &mut attr.meta else {
			continue;
		};
		if !list.path.is_ident("wasm_bindgen") {
			continue;
		}
		let mut out = TokenStream::new();
		for part in crate::split(list.tokens.clone(), ',') {
			let extends = matches!(&part[..], [TokenTree::Ident(name), ..] if name == "extends");
			if extends {
				let path: TokenStream = part[2..].iter().cloned().collect();
				if let Ok(mut path) = syn::parse2::<syn::Path>(path) {
					lifetimes.visit_path_mut(&mut path);
					if let PathArguments::AngleBracketed(a) = &mut path.segments.last_mut().unwrap().arguments
					{
						a.colon2_token = Some(Default::default());
					}
					out.extend(quote!(extends = #path,));
					continue;
				}
			}
			out.extend(part);
			out.extend(quote!(,));
		}
		list.tokens = out;
	}
	lifetimes.common = common;
}

impl Tie {
	fn new(root: TokenStream) -> Self {
		Tie {
			root,
			imports: HashMap::new(),
			declared: HashSet::new(),
			statics: Vec::new(),
			bounds: Default::default(),
			export: None,
			more: TokenStream::new(),
		}
	}

	pub fn item(item: TokenStream, root: TokenStream) -> syn::Result<(TokenStream, Self)> {
		let mut tie = Tie::new(root);
		if tie.root.to_string() == "crate" {
			return Ok((item, tie)); // `wasm_bindgen` itself
		}
		let mut item: syn::Item = syn::parse2(item)?;
		match &mut item {
			syn::Item::ForeignMod(block) => tie.imports(block)?,
			syn::Item::Fn(function) => {
				tie.export(&mut function.sig)?;
			}
			syn::Item::Enum(item) => {
				let (root, name) = (&tie.root, &item.ident);
				tie.more = quote! {
					impl #root::tied::Tied<'_> for #name {}
					impl #root::tied::Rebind for #name {
						type In<'e> = #name;
					}
				};
				// One whose variants contain values is only for parameters.
				if item.variants.iter().all(|variant| variant.fields.is_empty()) {
					tie.more.extend(quote! {
						impl #root::tied::ToJs for #name {
							fn to_raw(self) -> #root::JsValue {
								self.into()
							}
						}
					});
				}
			}
			_ => {}
		}
		Ok((item.into_token_stream(), tie))
	}

	pub fn method(item: TokenStream, root: TokenStream) -> syn::Result<(TokenStream, Self)> {
		let mut tie = Tie::new(root);
		let mut method: syn::ImplItemFn = syn::parse2(item)?;
		tie.export(&mut method.sig)?;
		Ok((method.into_token_stream(), tie))
	}

	pub fn class(item: TokenStream, root: TokenStream) -> Self {
		let mut tie = Tie::new(root);
		if let Ok(item) = syn::parse2::<syn::ItemStruct>(item) {
			let (root, name) = (&tie.root, &item.ident);
			tie.more = quote! {
				impl #root::tied::Tied<'_> for #name {}
				impl #root::tied::Rebind for #name {
					type In<'e> = #name;
				}
				impl #root::tied::ToJs for #name {
					fn to_raw(self) -> #root::JsValue {
						self.into()
					}
				}
			};
		}
		tie
	}

	/// Keeps the function as it is for Rust, with lifetimes. The code that JavaScript calls it with makes the
	/// values, which it can only do for a lifetime that means nothing there.
	fn export(&mut self, sig: &mut syn::Signature) -> syn::Result<()> {
		struct Static(Option<proc_macro2::Span>);
		impl<'a> Visit<'a> for Static {
			fn visit_angle_bracketed_generic_arguments(
				&mut self,
				a: &'a syn::AngleBracketedGenericArguments,
			) {
				for argument in &a.args {
					if let GenericArgument::Lifetime(lifetime) = argument {
						if lifetime.ident == "static" {
							self.0 = Some(lifetime.span());
						}
					}
				}
				syn::visit::visit_angle_bracketed_generic_arguments(self, a);
			}
		}
		let mut given = Static(None);
		given.visit_signature(sig);
		if let Some(span) = given.0 {
			let message = "a value from JavaScript only exists as long as its engine; leave out `'static`";
			return Err(syn::Error::new(span, message));
		}
		let declared = HashSet::new();
		let mut lifetimes = Lifetimes {
			declared: &declared,
			lifetime: parse_quote!('e),
			all: false,
			common: false,
			used: false,
		};
		let mut own = sig.clone();
		lifetimes.visit_signature_mut(&mut own);
		let named = own.generics.lifetimes().any(|l| l.lifetime.ident == "e");
		if lifetimes.used && !named {
			own.generics.params.insert(0, parse_quote!('e));
		}
		let (name, generics, inputs, output) = (&own.ident, &own.generics, &own.inputs, &own.output);
		self.export = Some((name.clone(), quote!(#generics (#inputs) #output)));

		let only_lifetimes = |p: &GenericParam| !matches!(p, GenericParam::Lifetime(_));
		sig.generics.params = std::mem::take(&mut sig.generics.params)
			.into_iter()
			.filter(only_lifetimes)
			.collect();
		let mut lifetimes = Lifetimes {
			declared: &declared,
			lifetime: parse_quote!('static),
			all: true,
			common: false,
			used: false,
		};
		lifetimes.visit_signature_mut(sig);
		let root = &self.root;
		for input in &mut sig.inputs {
			if let syn::FnArg::Typed(input) = input {
				if matches!(&*input.ty, Type::Reference(ty) if is_engine(&ty.elem)) {
					// The official macro would only lend what is behind a reference for the call.
					*input.ty = parse_quote!(#root::native::Lent);
				}
			}
		}
		Ok(())
	}

	fn imports(&mut self, block: &mut syn::ItemForeignMod) -> syn::Result<()> {
		let mut declared = HashSet::new();
		for item in &block.items {
			if let ForeignItem::Type(ty) = item {
				declared.insert(ty.ident.to_string());
			}
		}
		self.declared = declared.clone();
		let root = self.root.clone();
		// The official macro can't do static properties of types with lifetimes. Those of the class itself, such
		// as `Symbol.iterator`, never change, so they can be statics. That leaves out `Error.stackTraceLimit`
		// and the likes of `RegExp.$1`.
		let items = std::mem::take(&mut block.items);
		for item in items {
			match item {
				ForeignItem::Fn(function)
					if has_attribute(&function.attrs, "static_method_of") && is_accessor(&function.attrs) =>
				{
					if let syn::ReturnType::Type(_, ty) = &function.sig.output {
						let class = value_of(&function.attrs, "static_method_of").unwrap();
						if class.to_string() == ty.to_token_stream().to_string() {
							block.items.push(self.static_property(&function, ty));
						}
					}
				}
				item => block.items.push(item),
			}
		}
		for item in &mut block.items {
			let mut lifetimes = Lifetimes {
				declared: &declared,
				lifetime: parse_quote!('e),
				all: false,
				common: crate::internal(),
				used: false,
			};
			match item {
				ForeignItem::Type(ty) => {
					let own = ty.generics.lifetimes().any(|l| l.lifetime.ident == "e");
					if !own {
						ty.generics.params.insert(0, parse_quote!('e));
					}
					lifetimes.visit_generics_mut(&mut ty.generics);
					tie_attributes(&mut ty.attrs, &mut lifetimes);
					// They all are values, and work wherever a value does.
					if !has_attribute(&ty.attrs, "no_deref") {
						ty.attrs
							.push(parse_quote!(#[wasm_bindgen(extends = #root::tied::JsValue::<'e>)]));
					}
					self.more.extend(tie_type(ty, &root));
				}
				ForeignItem::Fn(function) => {
					let engine = self.engine_parameter(function);
					self.imports.insert(function.sig.ident.to_string(), engine);
					let sig = &mut function.sig;
					lifetimes.visit_signature_mut(sig);
					for param in &mut sig.generics.params {
						if let GenericParam::Type(ty) = param {
							ty.bounds.push(parse_quote!(#root::tied::Tied<'e>));
							lifetimes.used = true;
						}
					}
					let named = sig.generics.lifetimes().any(|l| l.lifetime.ident == "e");
					if lifetimes.used && !named {
						sig.generics.params.insert(0, parse_quote!('e));
					}
					if let Some(class) = value_of(&function.attrs, "static_method_of") {
						let class = class.into_iter().next().unwrap();
						if declared.contains(&class.to_string()) || JS_SYS.contains(&&*class.to_string()) {
							let method = self.static_method(function, class);
							self.statics.push(method);
						}
					}
				}
				ForeignItem::Static(item) => {
					lifetimes.lifetime = parse_quote!('static);
					lifetimes.visit_type_mut(&mut item.ty);
				}
				_ => {}
			}
		}
		Ok(())
	}

	/// Takes the parameter for the engine out of a function, as JavaScript doesn't have it. If it isn't there,
	/// this adds an error and goes on as if it was, so that there are no others about the same thing.
	fn engine_parameter(&mut self, function: &mut syn::ForeignItemFn) -> EngineParameter {
		let root = &self.root;
		let default = EngineParameter {
			name: quote!(__engine),
			lifetime: None,
			ty: quote!(#root::native::Engine),
		};
		if crate::internal() {
			return default; // The declarations of the official `js-sys` don't have it.
		}
		let name = &function.sig.ident;
		let method = has_attribute(&function.attrs, "method");
		let inputs = &mut function.sig.inputs;
		let of = |input: &syn::FnArg| match input {
			syn::FnArg::Typed(input) => match &*input.ty {
				Type::Reference(ty) if ty.mutability.is_none() && is_engine(&ty.elem) => {
					Some(EngineParameter {
						name: match &*input.pat {
							syn::Pat::Wild(_) => quote!(__engine),
							name => name.to_token_stream(),
						},
						lifetime: ty.lifetime.clone(),
						ty: ty.elem.to_token_stream(),
					})
				}
				_ => None,
			},
			_ => None,
		};
		let first = inputs.first().and_then(of);
		if let (false, Some(engine)) = (method, first) {
			*inputs = std::mem::take(inputs).into_iter().skip(1).collect();
			return engine;
		}
		let almost = |input: &syn::FnArg| match input {
			syn::FnArg::Typed(input) => match &*input.ty {
				Type::Reference(ty) => is_engine(&ty.elem),
				ty => is_engine(ty),
			},
			_ => false,
		};
		let misplaced = inputs.iter().any(almost);
		if method && !misplaced {
			return default;
		}
		let message = if method {
			format!("`{name}` is a method, which gets the engine from `this`; remove the `Engine` parameter")
		} else if misplaced {
			format!("the first parameter of `{name}` has to be `engine: &Engine`")
		} else {
			format!("`{name}` needs an engine to run in; add `engine: &Engine` as its first parameter")
		};
		let error = match inputs.first() {
			Some(_) if misplaced => syn::Error::new_spanned(inputs.iter().find(|i| almost(i)), message),
			Some(first) => syn::Error::new_spanned(first, message),
			None => syn::Error::new_spanned(name, message),
		};
		self.more.extend(error.into_compile_error());
		*inputs = std::mem::take(inputs)
			.into_iter()
			.filter(|input| !almost(input))
			.collect();
		default
	}

	fn static_property(&mut self, function: &syn::ForeignItemFn, ty: &Type) -> ForeignItem {
		let (root, attrs, vis, name) = (&self.root, &function.attrs, &function.vis, &function.sig.ident);
		let class = value_of(attrs, "static_method_of").unwrap();
		let text = |tokens: TokenStream| tokens.to_string().trim_matches('"').to_owned();
		let js_name = value_of(attrs, "js_name").map(text).unwrap_or(name.to_string());
		let js_class = value_of(attrs, "js_class").map(text).unwrap_or(class.to_string());
		let outer = attrs.iter().filter(|attr| !attr.path().is_ident("wasm_bindgen"));
		let inner = quote::format_ident!("__{}_{}", class.to_string(), name);
		self.more.extend(quote! {
			impl<'e> #class<'e> {
				#(#outer)*
				#vis fn #name(engine: &'e #root::native::Engine) -> #ty<'e> {
					#inner.with(engine, ::core::clone::Clone::clone)
				}
			}
		});
		parse_quote! {
			#[allow(non_upper_case_globals)]
			#[wasm_bindgen(thread_local_v2, js_namespace = #js_class, js_name = #js_name)]
			static #inner: #ty;
		}
	}

	/// The official macro doesn't make static methods of types with lifetimes. So this turns one into a function
	/// in a JavaScript namespace, which is the same thing, and returns a method that calls that.
	fn static_method(&mut self, function: &mut syn::ForeignItemFn, class: TokenTree) -> [TokenStream; 4] {
		// The official macro makes it a method then, although one without lifetimes.
		let attrs = &mut function.attrs;
		let text = |tokens: TokenStream| tokens.to_string().trim_matches('"').to_owned();
		let js_class = value_of(attrs, "js_class").map(text).unwrap_or(class.to_string());
		let name = function.sig.ident.clone();
		let js_name = value_of(attrs, "js_name").map(text).unwrap_or(name.to_string());
		let mut namespace = Vec::new();
		if let Some(given) = value_of(attrs, "js_namespace") {
			for token in given {
				match token {
					TokenTree::Group(list) => {
						for part in crate::split(list.stream(), ',') {
							namespace.push(text(part.into_iter().collect()));
						}
					}
					token => namespace.push(text(token.into())),
				}
			}
		}
		let on = self.declared.contains(&js_class).then(|| quote!(Self::));
		namespace.push(js_class);
		let others: Vec<_> = ["catch", "variadic", "structural"]
			.into_iter()
			.filter(|name| has_attribute(attrs, name))
			.map(|name| Ident::new(name, name_span(&class)))
			.collect();
		attrs.retain(|attr| !attr.path().is_ident("wasm_bindgen"));
		let outer: Vec<_> = attrs.clone();
		attrs.retain(|attr| attr.path().is_ident("cfg"));
		attrs.push(
			parse_quote!(#[wasm_bindgen(js_namespace = [#(#namespace),*], js_name = #js_name #(, #others)*)]),
		);
		let inner = quote::format_ident!("__{}_{}", class.to_string(), name);
		let vis = std::mem::replace(&mut function.vis, syn::Visibility::Inherited);
		let sig = &mut function.sig;
		let engine = self.imports.remove(&name.to_string()).unwrap();
		self.imports.insert(inner.to_string(), engine.clone());
		let EngineParameter {
			name: engine,
			lifetime,
			ty: engine_type,
		} = engine;
		let lifetime = lifetime.unwrap_or(parse_quote!('e));

		let mut outside = sig.clone();
		let is_e = |p: &GenericParam| matches!(p, GenericParam::Lifetime(l) if l.lifetime.ident == "e");
		outside.generics.params = outside.generics.params.into_iter().filter(|p| !is_e(p)).collect();
		let arguments: Vec<_> = sig
			.inputs
			.iter()
			.filter_map(|input| match input {
				syn::FnArg::Typed(input) => Some(&input.pat),
				_ => None,
			})
			.collect();
		let (generics, _, _) = outside.generics.split_for_impl();
		let (inputs, output) = (&outside.inputs, &outside.output);
		let start = quote! {
			#[automatically_derived]
			impl<'e> #class<'e>
		};
		let header = quote! {
			#[allow(nonstandard_style, clippy::all)]
			#(#outer)*
			#vis fn #name #generics (#engine: &#lifetime #engine_type, #inputs) #output
		};
		let body = quote!(#on #inner(#engine, #(#arguments),*));
		sig.ident = inner.clone();
		[quote!(#inner), start, header, body]
	}

	/// Adds the engine to what the official macro has made of it.
	pub fn finish(self, tokens: TokenStream) -> TokenStream {
		let mut out = self.functions(tokens);
		out.extend(self.more);
		for [inner, start, header, body] in self.statics {
			let bounds = self.bounds.borrow().get(&inner.to_string()).cloned();
			out.extend(quote!(#start { #header #bounds { #body } }));
		}
		out
	}

	fn functions(&self, tokens: TokenStream) -> TokenStream {
		let tokens: Vec<TokenTree> = tokens.into_iter().collect();
		let mut out = TokenStream::new();
		let mut i = 0;
		let mut asynchronous = false;
		while i < tokens.len() {
			if let TokenTree::Ident(ident) = &tokens[i] {
				if ident == "async" {
					asynchronous = true;
				}
				if let (true, Some(TokenTree::Ident(name))) = (ident == "fn", tokens.get(i + 1)) {
					let brace =
						|t: &TokenTree| matches!(t, TokenTree::Group(g) if g.delimiter() == Delimiter::Brace);
					let end = tokens[i..].iter().position(brace).map(|at| at + i);
					if let Some(end) = end {
						let header = &tokens[i + 2..end];
						let TokenTree::Group(body) = &tokens[end] else {
							unreachable!()
						};
						if let Some(engine) = self.imports.get(&name.to_string()) {
							out.extend(tokens[i..i + 2].iter().cloned());
							out.extend(self.import(header, body, engine, asynchronous));
							let whole = |t: &TokenTree| matches!(t, TokenTree::Ident(i) if i == "where");
							if let Some(at) = header.iter().position(whole) {
								let bounds = header[at..].iter().cloned().collect();
								let bounds = official_values(bounds, &self.root);
								self.bounds.borrow_mut().insert(name.to_string(), bounds);
							}
							i = end + 1;
							asynchronous = false;
							continue;
						}
						if let Some((export, header)) = &self.export {
							if name == export {
								out.extend(tokens[i..i + 2].iter().cloned());
								out.extend(header.clone());
								out.extend([tokens[end].clone()]);
								i = end + 1;
								continue;
							}
						}
					}
					asynchronous = false;
				}
			}
			if let [TokenTree::Ident(word), TokenTree::Ident(name), TokenTree::Group(_), ..] = &tokens[i..] {
				// It uses this for functions whose namespace is a type.
				if word == "impl" && self.declared.contains(&name.to_string()) {
					out.extend(quote!(impl #name<'_>));
					i += 2;
					continue;
				}
			}
			let bare = !matches!(tokens.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == '<')
				&& !matches!(i.checked_sub(1).map(|i| &tokens[i]), Some(TokenTree::Punct(p)) if p.as_char() == ':');
			match &tokens[i] {
				// These have the official types in scope.
				TokenTree::Group(inner) if imports_official(inner) => {
					out.extend([tokens[i].clone()]);
				}
				TokenTree::Group(inner) => out.extend([group(inner, self.functions(inner.stream()))]),
				TokenTree::Ident(ident) if ident == "JsValue" && bare && !self.imports.is_empty() => {
					let root = &self.root;
					out.extend(quote!(#root::JsValue));
				}
				token => out.extend([token.clone()]),
			}
			i += 1;
		}
		out
	}

	/// The rest of an imported function, from its generics on.
	fn import(
		&self,
		header: &[TokenTree],
		body: &proc_macro2::Group,
		engine: &EngineParameter,
		asynchronous: bool,
	) -> TokenStream {
		let root = &self.root;
		let mut out = TokenStream::new();
		let at = header
			.iter()
			.position(|t| matches!(t, TokenTree::Group(g) if g.delimiter() == Delimiter::Parenthesis))
			.expect("a function has parameters");
		let TokenTree::Group(parameters) = &header[at] else {
			unreachable!()
		};
		let mut first = parameters.stream().into_iter();
		let method = matches!(first.next(), Some(TokenTree::Punct(p)) if p.as_char() == '&')
			&& parameters
				.stream()
				.into_iter()
				.take(4)
				.any(|t| matches!(t, TokenTree::Ident(i) if i == "self"));
		out.extend(header[..at].iter().cloned());
		let engine = if method {
			out.extend([header[at].clone()]);
			quote!(#root::native::Using::value(::core::convert::AsRef::<#root::JsValue>::as_ref(self)))
		} else {
			// Its lifetime has a name if anything else has the same.
			let named = |tokens: &[TokenTree]| {
				tokens
					.iter()
					.cloned()
					.collect::<TokenStream>()
					.to_string()
					.contains("'e")
			};
			let EngineParameter { name, lifetime, ty } = engine;
			let lifetime = if let Some(lifetime) = lifetime {
				quote!(#lifetime)
			} else if named(header) || body.stream().to_string().contains("'e") {
				quote!('e)
			} else {
				quote!('_)
			};
			let rest = parameters.stream();
			let new = quote!(#name: &#lifetime #ty, #rest);
			out.extend([group(parameters, new)]);
			quote!(#root::native::Using::engine(#name))
		};
		out.extend(official_values(header[at + 1..].iter().cloned().collect(), root));
		let body = official_values(body.stream(), root);
		out.extend(if asynchronous {
			quote!({ #root::native::with(|| #engine, async move { #body }).await })
		} else {
			quote!({ let __using = #engine; #body })
		});
		out
	}
}

/// Whether this is a block that has the official `JsValue` in scope.
fn imports_official(group: &proc_macro2::Group) -> bool {
	matches!(group.stream().into_iter().next(), Some(TokenTree::Ident(ident)) if ident == "use")
		&& group.stream().to_string().contains("JsCast")
}

/// In a function, the official macro calls its own type just `JsValue`, and lets that stand for any type
/// parameter. By now, the other one always has a lifetime.
fn official_values(tokens: TokenStream, root: &TokenStream) -> TokenStream {
	let mut out: Vec<TokenTree> = Vec::new();
	let mut tokens = tokens.into_iter().peekable();
	let is =
		|token: Option<&TokenTree>, c: char| matches!(token, Some(TokenTree::Punct(p)) if p.as_char() == c);
	while let Some(token) = tokens.next() {
		match token {
			TokenTree::Ident(ident)
				if ident == "JsValue" && !is(out.last(), ':') && !is(tokens.peek(), '<') =>
			{
				out.extend(quote!(#root::JsValue));
			}
			TokenTree::Ident(ident)
				if ident == "JsValue" && is(out.last(), ':') && !is(tokens.peek(), '<') =>
			{
				// `T: JsValue` can't be, so this ends a path, unless it is what a parameter is.
				let path = matches!(&out[..], [.., TokenTree::Punct(a), _] if a.as_char() == ':');
				if path {
					out.push(TokenTree::Ident(ident));
				} else {
					out.extend(quote!(#root::JsValue));
				}
			}
			TokenTree::Group(inner) => out.push(group(&inner, official_values(inner.stream(), root))),
			token => out.push(token),
		}
	}
	out.into_iter().collect()
}

/// Says that a type has the lifetime of the engine.
fn tie_type(ty: &syn::ForeignItemType, root: &TokenStream) -> TokenStream {
	let name = &ty.ident;
	let cfgs: Vec<_> = ty.attrs.iter().filter(|a| a.path().is_ident("cfg")).collect();
	let (generics, arguments, where_clause) = ty.generics.split_for_impl();
	let types: Vec<_> = ty.generics.type_params().map(|p| &p.ident).collect();
	let own = where_clause
		.map(|w| w.predicates.iter().collect::<Vec<_>>())
		.unwrap_or_default();
	let bounds = ty.generics.type_params().filter(|p| !p.bounds.is_empty());
	let rebound: Vec<_> = bounds
		.map(|p| {
			let (name, bounds) = (&p.ident, &p.bounds);
			quote!(for<'x> <#name as #root::tied::Rebind>::In<'x>: #bounds)
		})
		.collect();
	quote! {
		#(#cfgs)*
		impl #generics #root::tied::Tied<'e> for #name #arguments
		where
			#(#own,)*
			#(#types: #root::tied::Tied<'e>,)*
		{}
		#(#cfgs)*
		impl #generics #root::tied::Rebind for #name #arguments
		where
			#(#own,)*
			#(#types: #root::tied::Rebind,)*
			#(#rebound,)*
		{
			type In<'x> = #name<'x, #(<#types as #root::tied::Rebind>::In<'x>),*>;
		}
	}
}
