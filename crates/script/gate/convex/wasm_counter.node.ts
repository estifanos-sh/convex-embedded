// The gate lists its rows by importing the bundled modules in Node 24, which lacks the
// `Uint8Array.fromBase64` esbuild's binary loader calls for a `.wasm` import's bytes; both
// runtimes the gate compares define it, so this defines nothing there.
if (typeof Reflect.get(Uint8Array, "fromBase64") !== "function") {
  Object.defineProperty(Uint8Array, "fromBase64", {
    value: (text: string) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0)),
    writable: true,
    configurable: true,
  });
}
