import module from "./compact.wasm";
import { instantiate, type WasmAbi } from "./wasm";

const abi: WasmAbi = {
  exports: {
    memory: "memory",
    input_alloc: "function",
    input_free: "function",
    output_pointer: "function",
    output_len: "function",
    error_pointer: "function",
    error_len: "function",
    update_import: "function",
    snapshot_export: "function",
  },
  random: false,
};

export function instantiateCompact(): WebAssembly.Instance {
  return instantiate(module, abi);
}
