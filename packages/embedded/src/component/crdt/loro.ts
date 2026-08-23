import module from "./loro.wasm";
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
    materialize_json: "function",
  },
  random: true,
};

export function instantiateLoro(): WebAssembly.Instance {
  return instantiate(module, abi);
}
