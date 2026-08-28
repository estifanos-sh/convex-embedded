import module from "./scalar.wasm";
import { instantiate, type WasmAbi } from "./wasm";

const abi: WasmAbi = {
  exports: {
    memory: "memory",
    __getrandom_custom: "function",
    input_alloc: "function",
    input_free: "function",
    output_pointer: "function",
    output_len: "function",
    error_pointer: "function",
    error_len: "function",
    verify_reset: "function",
    verify_base_import: "function",
    intent_verify: "function",
    materialize_json: "function",
    snapshot_export: "function",
  },
  random: true,
};

export function instantiateScalar(): WebAssembly.Instance {
  return instantiate(module, abi);
}
