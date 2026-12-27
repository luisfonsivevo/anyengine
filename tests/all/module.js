// Has what makes rewriting `import` and `export` hard.
import zero, { one as first, two } from "./folder/numbers.js";
import * as numbers from './folder/numbers.js'
export { next as renamed };

const text = "export default 1", regexp = /[}]/;
export default function greet(name) {
	return `${regexp} is ${`not \`${"code"}\``} ${name}`;
}

let n = zero;
export function next() { return ++n; }
export const LIST = [first, two, numbers.three], other = { export: text }, { a, b: [c] } = { a: 1, b: [2] }
