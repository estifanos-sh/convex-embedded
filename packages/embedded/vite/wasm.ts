import type { Plugin } from "vite";

/**
 * Component CRDT artifacts are imported statically (the Convex UDF runtime refuses dynamic import
 * inside a query or mutation), so the test pipeline has to resolve `.wasm` the way Convex's bundler
 * does: compile the bytes and export the module. Vite's builtin fallback rejects the bare form.
 */
const CRDT_ARTIFACT = /[/\\]component[/\\]crdt[/\\][^/\\]+\.wasm$/;

export function crdtWasm(): Plugin {
  return {
    name: "convex-embedded:test-crdt-wasm",
    enforce: "pre",
    load(id) {
      if (id.includes("?") || !CRDT_ARTIFACT.test(id)) return null;
      return `import { readFileSync } from "node:fs";
export default new WebAssembly.Module(readFileSync(${JSON.stringify(id)}));`;
    },
  };
}
