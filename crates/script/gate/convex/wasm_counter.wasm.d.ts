// A `.wasm` import, as Convex's bundler makes one: a compiled `WebAssembly.Module`.
declare module "*.wasm" {
  const module: WebAssembly.Module;
  export default module;
}
