export type WasmAbi = {
  readonly exports: Readonly<Record<string, "function" | "global" | "memory" | "table" | "tag">>;
  readonly random: boolean;
};

export function instantiate(module: WebAssembly.Module, abi: WasmAbi): WebAssembly.Instance {
  const imports = WebAssembly.Module.imports(module);
  if (
    imports.length !== Number(abi.random) ||
    (abi.random &&
      (imports[0]?.module !== "env" ||
        imports[0]?.name !== "random_get" ||
        imports[0]?.kind !== "function"))
  ) {
    throw new Error("Unexpected CRDT Wasm imports.");
  }
  const actual = WebAssembly.Module.exports(module);
  const expected = Object.entries(abi.exports);
  if (
    actual.length !== expected.length ||
    actual.some(({ name, kind }) => abi.exports[name] !== kind)
  ) {
    throw new Error("Unexpected CRDT Wasm exports.");
  }
  let memory: WebAssembly.Memory | undefined;
  const instance = new WebAssembly.Instance(
    module,
    abi.random
      ? {
          env: {
            random_get(pointer: number, length: number) {
              if (!memory)
                throw new Error("CRDT Wasm random import ran before memory was available.");
              crypto.getRandomValues(
                new Uint8Array(memory.buffer).subarray(pointer, pointer + length),
              );
              return 0;
            },
          },
        }
      : {},
  );
  const exported = instance.exports.memory;
  if (!(exported instanceof WebAssembly.Memory)) throw new Error("CRDT Wasm has no linear memory.");
  memory = exported;
  return instance;
}
