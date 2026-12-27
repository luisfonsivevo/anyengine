//! Lists the types in the official `js-sys`, for `#[wasm_bindgen]` to know which ones have a lifetime.

include!("../official.rs");

fn main() {
	println!("cargo::rerun-if-changed=build.rs");
	println!("cargo::rerun-if-changed=../official.rs");
	let source = source_of(|| {
		js_sys::Array::new();
	});
	let mut names = Vec::new();
	for file in ["lib.rs", "Temporal.rs"] {
		let text = fs::read_to_string(source.join(file)).unwrap();
		for line in text
			.lines()
			.filter_map(|line| line.trim_start().strip_prefix("pub type "))
		{
			let end = line.find(|c: char| !c.is_alphanumeric()).unwrap();
			if end > 0 {
				names.push(line[..end].to_owned());
			}
		}
		// These are declared by a macro, from a list of `Name: type,`.
		for line in text
			.lines()
			.filter_map(|line| line.trim_start().split_once("Array: "))
		{
			names.push(format!("{}Array", line.0));
		}
	}
	fs::write(out_dir().join("types.rs"), format!("&{names:?}")).unwrap();
}
