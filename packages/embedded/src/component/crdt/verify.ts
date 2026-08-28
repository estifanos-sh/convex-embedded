import module from "./verify.wasm";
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
    verify_reset: "function",
    verify_base_import: "function",
    intent_verify: "function",
    snapshot_export: "function",
  },
  random: false,
};

export function instantiateVerify(): WebAssembly.Instance {
  return instantiate(module, abi);
}
