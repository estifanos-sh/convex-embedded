// A wasm-bindgen module (wasm-bindgen 0.2.129, `--target web`, of a small Rust crate), its bytes
// imported as Convex's bundler imports a `.wasm` file: a `WebAssembly.Module`.
import module from "./wasm_counter_bg.wasm";
import { initSync } from "./wasm_counter.bindgen.js";

initSync({ module });

export * from "./wasm_counter.bindgen.js";
export { default as initAsync } from "./wasm_counter.bindgen.js";
