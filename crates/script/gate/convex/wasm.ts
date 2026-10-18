// `WebAssembly`: the JS API as Convex's V8 answers it.
import { mutationGeneric } from "convex/server";

import { answer, caught, each, mutation, query, ticks } from "./lib.ts";
import * as wasm from "./wasm_bytes.ts";

/** A value of any type, for a row that hands the JS API what its types refuse. */
const loose = (value: unknown): any => value;

const describe = (o: object) =>
  Reflect.ownKeys(o).map((key) => {
    const d = Reflect.getOwnPropertyDescriptor(o, key);
    return [
      String(key),
      typeof d?.value,
      d?.writable,
      d?.enumerable,
      d?.configurable,
      typeof d?.get,
      typeof d?.set,
    ];
  });

const instance = (bytes: Uint8Array<ArrayBuffer>, imports?: WebAssembly.Imports) =>
  new WebAssembly.Instance(new WebAssembly.Module(bytes), imports);

const exports = (
  bytes: Uint8Array<ArrayBuffer>,
  imports?: WebAssembly.Imports,
): Record<string, any> => instance(bytes, imports).exports;

const env = () => {
  const log: unknown[] = [];
  const memory = new WebAssembly.Memory({ initial: 1 });
  const table = new WebAssembly.Table({ element: "anyfunc", initial: 2 });
  const counter = new WebAssembly.Global({ value: "i64", mutable: true }, 40n);
  return {
    log,
    memory,
    table,
    counter,
    imports: {
      env: {
        log: (...args: unknown[]) => void log.push(args),
        twice: (x: number) => x * 2,
        memory,
        table,
        base: 100,
        counter,
      },
    },
  };
};

export const namespace = query(() => ({
  keys: describe(WebAssembly),
  tag: Object.prototype.toString.call(WebAssembly),
  global: describe({
    WebAssembly: Reflect.getOwnPropertyDescriptor(globalThis, "WebAssembly")?.value,
  }),
  enumerable: Object.keys(WebAssembly),
  lengths: ["compile", "validate", "instantiate", "promising"].map((k) => [
    k,
    Reflect.get(WebAssembly, k).length,
    Reflect.get(WebAssembly, k).name,
  ]),
}));

export const classes = query(() =>
  ["Module", "Instance", "Memory", "Table", "Global", "Tag", "Exception", "Suspending"].map(
    (name) => {
      const C = Reflect.get(WebAssembly, name);
      return [
        name,
        C.name,
        C.length,
        describe(C),
        describe(C.prototype),
        Object.prototype.toString.call(C.prototype),
        C.prototype.constructor === C,
      ];
    },
  ),
);

export const errorClasses = query(() =>
  ["CompileError", "LinkError", "RuntimeError", "SuspendError"].map((name) => {
    const E = Reflect.get(WebAssembly, name);
    const e = new E("m", { cause: 1 });
    const called = E("n");
    return [
      E.name,
      E.length,
      Object.getPrototypeOf(E) === Error,
      Object.getPrototypeOf(E.prototype) === Error.prototype,
      describe(E.prototype),
      String(e),
      e.cause,
      e instanceof Error,
      called instanceof E,
      called.message,
      Object.prototype.toString.call(e),
      Object.keys(e),
    ];
  }),
);

export const withoutNew = query(() =>
  each(
    ["Module", "Instance", "Memory", "Table", "Global", "Tag", "Exception", "Suspending"].map(
      (name) => () => Reflect.get(WebAssembly, name)(),
    ),
  ),
);

export const validate = query(() =>
  each([
    () => WebAssembly.validate(wasm.arith),
    () => WebAssembly.validate(wasm.arith.buffer),
    () => WebAssembly.validate(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0])),
    () => WebAssembly.validate(new Uint8Array([0, 97, 115, 109, 2, 0, 0, 0])),
    () => WebAssembly.validate(new Uint8Array([])),
    () => WebAssembly.validate(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1])),
    () => WebAssembly.validate(new DataView(wasm.memory.buffer)),
    () => WebAssembly.validate(loose([0, 97, 115, 109])),
    () => WebAssembly.validate(loose(undefined)),
  ]),
);

export const moduleErrors = query(() =>
  each([
    () => new WebAssembly.Module(new Uint8Array([])),
    () => new WebAssembly.Module(new Uint8Array([1, 2, 3, 4])),
    () => new WebAssembly.Module(new Uint8Array([0, 97])),
    () => new WebAssembly.Module(new Uint8Array([0, 97, 115, 109, 2, 0, 0, 0])),
    () => new WebAssembly.Module(new Uint8Array([0, 97, 115, 109, 1, 0])),
    () => new WebAssembly.Module(loose("x")),
    () => new WebAssembly.Module(loose(undefined)),
  ]),
);

export const moduleCompileErrorClass = query(() => {
  try {
    new WebAssembly.Module(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0]));
    return "compiled";
  } catch (error) {
    return [
      error instanceof WebAssembly.CompileError,
      loose(error).name,
      loose(error).message.startsWith("WebAssembly.Module(): "),
    ];
  }
});

export const moduleReflection = query(() => {
  const arith = new WebAssembly.Module(wasm.arith);
  const imports = new WebAssembly.Module(wasm.imports);
  return {
    exports: WebAssembly.Module.exports(arith),
    imports: WebAssembly.Module.imports(imports),
    importsOfArith: WebAssembly.Module.imports(arith),
    keys: Object.keys(loose(WebAssembly.Module.exports(arith)[0])),
    tag: Object.prototype.toString.call(arith),
    proto: Object.getPrototypeOf(arith) === WebAssembly.Module.prototype,
    own: Reflect.ownKeys(arith),
  };
});

export const moduleReflectionErrors = query(() =>
  each([
    () => WebAssembly.Module.exports(loose({})),
    () => WebAssembly.Module.imports(loose(undefined)),
    () => WebAssembly.Module.customSections(loose({}), "x"),
    () => loose(WebAssembly.Module).customSections(new WebAssembly.Module(wasm.custom)),
  ]),
);

export const customSections = query(() => {
  const module = new WebAssembly.Module(wasm.custom);
  const text = (b: ArrayBuffer) => new TextDecoder().decode(b);
  return [
    WebAssembly.Module.customSections(module, "note").map(text),
    WebAssembly.Module.customSections(module, "other").map(text),
    WebAssembly.Module.customSections(module, "missing").length,
    WebAssembly.Module.customSections(module, loose({ toString: () => "other" })).map(text),
    WebAssembly.Module.customSections(module, "note")[0] instanceof ArrayBuffer,
  ];
});

export const arithmetic = query(() => {
  const e = exports(wasm.arith);
  return [
    e.add(2, 3),
    e.add(2147483647, 1),
    e.add("4", { valueOf: () => 5 }),
    e.add(1.9, -1.9),
    e.add(undefined, null),
    e.add(),
    e.add(1, 2, 3),
    String(e.add64(2n ** 63n - 1n, 1n)),
    String(e.add64(1n, 2n)),
    typeof e.add64(1n, 2n),
    String(e.add64(true, "7")),
    e.mulf32(1.1, 3),
    e.divf64(1, 3),
    e.divf64(1, 0),
    e.divf64(0, 0),
    e.pair(-4).map(String),
    e.none(),
    e.splat(9),
  ];
});

export const conversionErrors = query(() => {
  const e = exports(wasm.arith);
  return each([
    () => e.add64(1, 2),
    () => e.add64(undefined, 1n),
    () => e.add64("x", 1n),
    () => e.add64(Symbol("s"), 1n),
    () => e.add(1n, 2),
    () => e.add(Symbol("s"), 2),
    () => e.add({ valueOf: () => ({}), toString: () => ({}) }, 1),
    () => e.add({ [Symbol.toPrimitive]: () => 6 }, 1),
    () => e.v128(1),
    () => e.add64(null, 1n),
  ]);
});

export const exportedFunctions = query(() => {
  const i = instance(wasm.arith);
  const e: any = i.exports;
  return {
    names: Object.keys(e).map((k) => [k, typeof e[k], e[k].name, e[k].length]),
    alias: e.alias === e.add,
    stable: i.exports === i.exports,
    frozen: Object.isFrozen(e),
    proto: Object.getPrototypeOf(e),
    own: Object.getOwnPropertyNames(e.add),
    descriptor: describe(e).slice(0, 2),
    construct: (() => {
      try {
        new e.add();
        return "constructed";
      } catch (error) {
        return caught(error);
      }
    })(),
    hasPrototype: "prototype" in e.add,
    fnProto: Object.getPrototypeOf(e.add) === Function.prototype,
  };
});

export const instanceErrors = query(() =>
  each([
    () => new WebAssembly.Instance(loose({})),
    () => new WebAssembly.Instance(new WebAssembly.Module(wasm.imports)),
    () => new WebAssembly.Instance(new WebAssembly.Module(wasm.imports), loose(5)),
    () => new WebAssembly.Instance(new WebAssembly.Module(wasm.imports), {}),
    () => new WebAssembly.Instance(new WebAssembly.Module(wasm.imports), { env: { log: 1 } }),
    () => new WebAssembly.Instance(new WebAssembly.Module(wasm.arith), loose(5)),
    () => Reflect.get(WebAssembly.Instance.prototype, "exports"),
  ]),
);

export const linkErrors = query(() => {
  const module = new WebAssembly.Module(wasm.needs);
  const good = (): Record<string, any> => ({
    mem: new WebAssembly.Memory({ initial: 2, maximum: 3 }),
    f: (x: number) => x,
    t: new WebAssembly.Table({ element: "anyfunc", initial: 1 }),
    g: 5n,
  });
  const arith: any = exports(wasm.arith);
  const link = (patch: object) =>
    new WebAssembly.Instance(module, { env: { ...good(), ...patch } });
  return each([
    () => Object.keys(new WebAssembly.Instance(module, { env: good() }).exports),
    () => link({ mem: {} }),
    () => link({ mem: new WebAssembly.Memory({ initial: 1 }) }),
    () => link({ mem: new WebAssembly.Memory({ initial: 2 }) }),
    () => link({ mem: new WebAssembly.Memory({ initial: 2, maximum: 5 }) }),
    () => link({ f: arith.add }),
    () => link({ t: {} }),
    () => link({ t: new WebAssembly.Table({ element: "externref", initial: 1 }) }),
    () => link({ g: 5 }),
    () => link({ g: "5" }),
    () => link({ g: new WebAssembly.Global({ value: "i32" }, 1) }),
    () => link({ g: new WebAssembly.Global({ value: "i64", mutable: true }, 1n) }),
    () => link({ f: undefined }),
  ]);
});

export const imported = query(() => {
  const { log, memory, table, counter, imports } = env();
  const i = instance(wasm.imports, imports);
  const e: any = i.exports;
  const result = e.run(7);
  e.bump();
  new Uint32Array(memory.buffer)[1] = 77;
  return {
    result,
    log: log.map((args) => loose(args).map((v: unknown) => [typeof v, String(v)])),
    counter: String(counter.value),
    sameMemory: e.memory === memory,
    sameTable: e.table === table,
    sameCounter: e.counter === counter,
    base: [e.base instanceof WebAssembly.Global, e.base.value],
    peek: e.peek(4),
  };
});

export const importOrder = query(() => {
  const reads: string[] = [];
  const spy = (name: string, value: object) =>
    new Proxy(value, {
      get(target, key, receiver) {
        reads.push(`${name}.${String(key)}`);
        return Reflect.get(target, key, receiver);
      },
    });
  const { imports } = env();
  try {
    instance(wasm.imports, loose(spy("imports", { env: spy("env", imports.env) })));
  } catch (error) {
    reads.push(caught(error));
  }
  return reads;
});

export const memory = query(() => {
  const m = new WebAssembly.Memory({ initial: 1, maximum: 3 });
  const first = m.buffer;
  const view = new Uint8Array(first);
  view[0] = 9;
  const same = m.buffer === first;
  const old = m.grow(1);
  const detached = [first.byteLength, view.length, loose(first).detached];
  const second = m.buffer;
  const kept = new Uint8Array(second)[0];
  const zero = m.grow(0);
  return {
    same,
    old,
    detached,
    length: second.byteLength,
    kept,
    zero,
    afterZero: [m.buffer === second, second.byteLength, m.buffer.byteLength],
    tooFar: (() => {
      try {
        return m.grow(2);
      } catch (error) {
        return caught(error);
      }
    })(),
    proto: Object.getPrototypeOf(first) === ArrayBuffer.prototype,
    resizable: loose(first).resizable,
    tag: Object.prototype.toString.call(m),
  };
});

export const memoryDescriptors = query(() =>
  each([
    () => new WebAssembly.Memory(loose(undefined)),
    () => new WebAssembly.Memory(loose({})),
    () => new WebAssembly.Memory({ initial: -1 }),
    () => new WebAssembly.Memory({ initial: NaN }),
    () => new WebAssembly.Memory({ initial: 65537 }),
    () => new WebAssembly.Memory({ initial: 2 ** 32 }),
    () => new WebAssembly.Memory({ initial: 2, maximum: 1 }),
    () => new WebAssembly.Memory({ initial: 1, maximum: 65537 }),
    () => new WebAssembly.Memory({ initial: 1.7 }).buffer.byteLength,
    () => new WebAssembly.Memory({ initial: loose("2") }).buffer.byteLength,
    () => new WebAssembly.Memory(loose({ minimum: 1 })).buffer.byteLength,
    () => new WebAssembly.Memory(loose({ initial: 1, minimum: 1 })),
    () => new WebAssembly.Memory({ initial: loose(1n) }),
    () => new WebAssembly.Memory({ initial: 0 }).buffer.byteLength,
    () => new WebAssembly.Memory(loose({ initial: 1, address: "i32" })).buffer.byteLength,
    () => new WebAssembly.Memory(loose({ initial: 1, address: "x" })),
    () => new WebAssembly.Memory({ initial: 1, maximum: undefined }).buffer.byteLength,
  ]),
);

export const memoryDescriptorOrder = query(() => {
  const reads: string[] = [];
  const descriptor = new Proxy(
    { initial: 1, maximum: 2 },
    {
      get(target, key, receiver) {
        reads.push(String(key));
        return Reflect.get(target, key, receiver);
      },
    },
  );
  new WebAssembly.Memory(descriptor);
  return reads;
});

const order = (make: (descriptor: object) => unknown, descriptor: object) => {
  const reads: string[] = [];
  const spy = new Proxy(descriptor, {
    get(target, key, receiver) {
      reads.push(String(key));
      return Reflect.get(target, key, receiver);
    },
  });
  try {
    make(spy);
  } catch (error) {
    reads.push(caught(error));
  }
  return reads;
};

export const descriptorOrders = query(() => [
  order((d) => new WebAssembly.Table(loose(d)), { element: "anyfunc", initial: 1, maximum: 2 }),
  order((d) => new WebAssembly.Table(loose(d)), { element: "anyfunc", minimum: 1 }),
  order((d) => new WebAssembly.Global(loose(d), 1), { value: "i32", mutable: true }),
  order((d) => new WebAssembly.Tag(loose(d)), { parameters: ["i32"] }),
  order((d) => new WebAssembly.Memory(loose(d)), { initial: 1, minimum: 2 }),
]);

export const memoryGrowErrors = query(() => {
  const m = new WebAssembly.Memory({ initial: 1 });
  return each([
    () => m.grow(-1),
    () => m.grow(NaN),
    () => m.grow(65536),
    () => m.grow(loose("1")),
    () => Reflect.apply(Reflect.get(WebAssembly.Memory.prototype, "grow"), {}, [1]),
    () => Reflect.get(WebAssembly.Memory.prototype, "buffer"),
    () => m.buffer.byteLength,
  ]);
});

export const memoryFromWasm = query(() => {
  const e = exports(wasm.memory);
  const memory: WebAssembly.Memory = e.memory;
  const before = memory.buffer;
  const text = new TextDecoder().decode(new Uint8Array(before, 8, 5));
  e.store(3, 200);
  const read = new Uint8Array(before)[3];
  const grown = e.grow(1);
  const failed = e.grow(10);
  const after = memory.buffer;
  new Uint8Array(after)[70000] = 5;
  return {
    text,
    read,
    grown,
    failed,
    detached: before.byteLength,
    size: e.size(),
    length: after.byteLength,
    load: e.load(70000),
    same: e.memory === memory,
  };
});

export const memoryGrowZeroFromWasm = query(() => {
  const e = exports(wasm.memory);
  const before = e.memory.buffer;
  e.grow(0);
  return [e.memory.buffer === before, before.byteLength];
});

export const bufferNotTransferable = query(() => {
  const m = new WebAssembly.Memory({ initial: 1 });
  return each([
    () => m.buffer.transfer().byteLength,
    () => m.buffer.transferToFixedLength(10).byteLength,
    () => m.buffer.byteLength,
    () => structuredClone(m.buffer, { transfer: [m.buffer] }).byteLength,
    () => m.buffer.slice(0, 4).byteLength,
    () => new ArrayBuffer(8).transfer(4).byteLength,
  ]);
});

export const traps = query(() => {
  const e = exports(wasm.traps);
  return each([
    () => e.unreachable(),
    () => e.oob(),
    () => e.div(1, 0),
    () => e.rem(1, 0),
    () => e.div(-2147483648, -1),
    () => e.trunc(NaN),
    () => e.trunc(1e30),
    () => e.indirect(1),
    () => e.indirect(5),
    () => e.mismatch(),
    () => e.recurse(),
    () => e.deep(1000),
    () => e.deep(20000),
    () => e.indirect(0),
  ]);
});

export const trapClass = query(() => {
  const e = exports(wasm.traps);
  try {
    e.unreachable();
    return "returned";
  } catch (error) {
    return [
      error instanceof WebAssembly.RuntimeError,
      error instanceof Error,
      loose(error).name,
      Object.prototype.toString.call(error),
    ];
  }
});

export const stackExhaustion = query(() => {
  const e = exports(wasm.traps);
  try {
    e.recurse();
    return "returned";
  } catch (error) {
    return [
      error instanceof RangeError,
      error instanceof WebAssembly.RuntimeError,
      loose(error).message,
    ];
  }
});

export const reentrant = query(() => {
  const calls: number[] = [];
  const e: Record<string, any> = exports(wasm.reenter, {
    env: {
      outer: (x: number) => {
        calls.push(x);
        return x < 3 ? e.inner(e.start(x + 1)) : e.inner(x);
      },
    },
  });
  return [e.start(1), calls];
});

export const hostThrows = query(() => {
  const e = exports(wasm.reenter, {
    env: {
      outer: () => {
        throw new TypeError("from js");
      },
    },
  });
  try {
    e.start(1);
    return "returned";
  } catch (error) {
    return caught(error);
  }
});

export const hostResults = query(() => {
  const results: unknown[] = [];
  for (const value of [5, "6", 7.9, undefined, null, true, { valueOf: () => 8 }]) {
    const e = exports(wasm.reenter, { env: { outer: () => value } });
    results.push(e.start(0));
  }
  const thrower = exports(wasm.reenter, { env: { outer: () => 1n } });
  try {
    thrower.start(0);
  } catch (error) {
    results.push(caught(error));
  }
  return results;
});

export const tables = query(() => {
  const e = exports(wasm.table);
  const table: WebAssembly.Table = e.table;
  const a = table.get(0);
  return {
    length: table.length,
    same: a === e.a,
    viaWasm: e.get(0) === e.a,
    b: [
      typeof table.get(1),
      table.get(1)?.(),
      table.get(1) === table.get(1),
      table.get(1) === e.get(1),
    ],
    bName: table.get(1)?.name,
    empty: table.get(2),
    call: [e.call(0), e.call(1)],
    set: (() => {
      table.set(2, e.a);
      return e.call(2);
    })(),
    grown: table.grow(2),
    after: table.length,
    cleared: (() => {
      table.set(0);
      return table.get(0);
    })(),
    tag: Object.prototype.toString.call(table),
  };
});

export const tableErrors = query(() => {
  const t = new WebAssembly.Table({ element: "anyfunc", initial: 1, maximum: 2 });
  return each([
    () => t.get(1),
    () => t.get(-1),
    () => t.set(5, null),
    () => t.set(0, () => 1),
    () => t.set(0, undefined),
    () => t.grow(5),
    () => new WebAssembly.Table(loose({ element: "i32", initial: 1 })),
    () => new WebAssembly.Table(loose({ initial: 1 })),
    () => new WebAssembly.Table(loose(undefined)),
    () => new WebAssembly.Table(loose({ element: "anyfunc" })),
    () => new WebAssembly.Table({ element: "anyfunc", initial: 2, maximum: 1 }),
    () => new WebAssembly.Table({ element: "anyfunc", initial: 10000001 }),
    () => Reflect.get(WebAssembly.Table.prototype, "length"),
  ]);
});

export const externrefTables = query(() => {
  const t = new WebAssembly.Table({ element: "externref", initial: 2 });
  const o = { a: 1 };
  t.set(0, o);
  t.set(1, -0);
  const grown = t.grow(1, "x");
  const d = new WebAssembly.Table({ element: "externref", initial: 1 });
  return [
    t.get(0) === o,
    Object.is(t.get(1), -0),
    grown,
    t.get(2),
    t.length,
    d.get(0),
    new WebAssembly.Table({ element: "externref", initial: 1 }, null).get(0),
  ];
});

export const globals = query(() => {
  const e = exports(wasm.globals);
  const i: WebAssembly.Global = e.i;
  i.value = 41;
  const before = e.read();
  i.value = 2 ** 31;
  return {
    before,
    wrapped: i.value,
    l: String(e.l.value),
    c: e.c.value,
    valueOf: e.c.valueOf(),
    immutable: (() => {
      try {
        e.c.value = 2;
        return "set";
      } catch (error) {
        return caught(error);
      }
    })(),
    same: e.i === e.i,
    tag: Object.prototype.toString.call(i),
  };
});

export const globalConstructors = query(() =>
  each([
    () => new WebAssembly.Global({ value: "i32" }).value,
    () => String(new WebAssembly.Global({ value: "i64" }).value),
    () => new WebAssembly.Global({ value: "f32" }, 1.1).value,
    () => new WebAssembly.Global({ value: "f64", mutable: true }, loose("2.5")).value,
    () => new WebAssembly.Global({ value: "externref" }).value,
    () => new WebAssembly.Global({ value: "externref" }, null).value,
    () => new WebAssembly.Global({ value: "anyfunc" }).value,
    () => new WebAssembly.Global({ value: "i64" }, loose(5)),
    () => new WebAssembly.Global(loose({ value: "v128" })),
    () => new WebAssembly.Global(loose({ value: "x" })),
    () => new WebAssembly.Global(loose(undefined)),
    () => new WebAssembly.Global({ value: "anyfunc" }, () => 1),
    () => Reflect.get(WebAssembly.Global.prototype, "value"),
    () => {
      const g = new WebAssembly.Global({ value: "i32" }, 1);
      g.value = 2;
      return g.value;
    },
  ]),
);

export const references = query(() => {
  const e = exports(wasm.refs);
  const o = {};
  return each([
    () => e.same(o) === o,
    () => e.same(undefined),
    () => e.same(null),
    () => e.same("s"),
    () => e.isnull(null),
    () => e.isnull(undefined),
    () => e.fn(e.same) === e.same,
    () => e.fn(null),
    () => e.fn(() => 1),
    () => {
      e.g.value = o;
      return e.g.value === o;
    },
  ]);
});

export const reexported = query(() => {
  const js = (x: number) => x + 1;
  const first = exports(wasm.reexport, { env: { f: js } });
  const second = exports(wasm.reexport, { env: { f: first.f } });
  return [
    first.f === js,
    first.f.name,
    first.f.length,
    first.f(1),
    second.f === first.f,
    second.g === first.g,
    first.g.name,
    first.table.get(0) === first.f,
    first.table.get(1) === first.g,
    first.table.get(2).name,
    first.table.get(2)(),
  ];
});

export const startFunction = query(() => {
  const seen: number[] = [];
  const e = exports(wasm.start, { env: { hello: (x: number) => void seen.push(x) } });
  return each([
    () => [seen, e.g()],
    () => instance(wasm.starttrap),
    () => instance(wasm.segment),
    () => instance(wasm.elements),
    () => instance(wasm.passive),
    () =>
      new WebAssembly.Instance(new WebAssembly.Module(wasm.offsets), {
        env: { at: 65534, m: new WebAssembly.Memory({ initial: 1 }) },
      }),
    () => {
      const m = new WebAssembly.Memory({ initial: 1 });
      new WebAssembly.Instance(new WebAssembly.Module(wasm.offsets), { env: { at: 4, m } });
      return new Uint8Array(m.buffer, 4, 2).join();
    },
  ]);
});

const compiled = async () => {
  const module = await WebAssembly.compile(wasm.arith);
  return each([
    () => module instanceof WebAssembly.Module,
    () => WebAssembly.compile(new Uint8Array([1, 2])),
    () => WebAssembly.compile(loose(5)),
    async () => WebAssembly.Module.exports(await WebAssembly.compile(wasm.arith.buffer)).length,
  ]);
};

export const compileAsync = query(() => compiled());

const instantiated = async () => {
  const { imports } = env();
  const fromBytes: any = await WebAssembly.instantiate(wasm.imports, imports);
  const fromModule = await WebAssembly.instantiate(new WebAssembly.Module(wasm.arith));
  return each([
    () => Object.keys(fromBytes),
    () =>
      fromBytes.module instanceof WebAssembly.Module &&
      fromBytes.instance instanceof WebAssembly.Instance,
    () => fromModule instanceof WebAssembly.Instance,
    () => loose(fromModule.exports).add(1, 2),
    () => WebAssembly.instantiate(wasm.imports),
    () => WebAssembly.instantiate(wasm.imports, loose(5)),
    () => WebAssembly.instantiate(loose("x")),
    () => WebAssembly.instantiate(new Uint8Array([0, 97, 115, 109, 9, 0, 0, 0])),
    () => WebAssembly.instantiate(wasm.starttrap),
  ]);
};

export const instantiateAsync = query(() => instantiated());

export const asyncOrder = query(() =>
  ticks((log) => {
    void WebAssembly.compile(wasm.arith).then(() => log.push("compiled"));
    void WebAssembly.instantiate(wasm.arith).then(() => log.push("instantiated bytes"));
    void WebAssembly.instantiate(new WebAssembly.Module(wasm.arith)).then(() =>
      log.push("instantiated module"),
    );
    void WebAssembly.compile(new Uint8Array([1])).catch(() => log.push("rejected"));
    void Promise.resolve().then(() => log.push("microtask"));
    log.push("sync");
  }),
);

export const instantiateReadsImportsSynchronously = query(() => {
  const reads: string[] = [];
  const imports = {
    get env() {
      reads.push("env");
      return env().imports.env;
    },
  };
  void WebAssembly.instantiate(new WebAssembly.Module(wasm.imports), imports);
  reads.push("returned");
  void WebAssembly.instantiate(wasm.imports, imports);
  reads.push("returned bytes");
  return reads;
});

export const tagsAndExceptions = query(() => {
  const tag = new WebAssembly.Tag({ parameters: ["i32", "i64", "externref"] });
  const other = new WebAssembly.Tag({ parameters: [] });
  const o = {};
  const exception = new WebAssembly.Exception(tag, [1.5, 2n, o]);
  return each([
    () => exception.getArg(tag, 0),
    () => String(exception.getArg(tag, 1)),
    () => exception.getArg(tag, 2) === o,
    () => exception.is(tag),
    () => exception.is(other),
    () => exception.getArg(other, 0),
    () => exception.getArg(tag, 3),
    () => exception instanceof Error,
    () => Object.prototype.toString.call(exception),
    () => Object.prototype.toString.call(tag),
    () => WebAssembly.JSTag instanceof WebAssembly.Tag,
    () => new WebAssembly.Exception(tag, [1]),
    () => new WebAssembly.Exception(loose({}), []),
    () => new WebAssembly.Tag(loose({})),
    () => new WebAssembly.Tag(loose({ parameters: ["x"] })),
    () => new WebAssembly.Tag(loose(undefined)),
    () => "stack" in new WebAssembly.Exception(other, [], { traceStack: true }),
    () => "stack" in new WebAssembly.Exception(other, []),
    () => Reflect.ownKeys(new WebAssembly.Exception(other, [])),
  ]);
});

export const suspending = query(() => {
  const e = exports(wasm.arith);
  const WebAssembly: any = globalThis.WebAssembly;
  return each([
    () => typeof new WebAssembly.Suspending(() => 1),
    () => new WebAssembly.Suspending(loose(5)),
    () => typeof WebAssembly.promising(e.add),
    () => WebAssembly.promising(loose(() => 1)),
    () => WebAssembly.promising(e.add)(2, 3),
    () => WebAssembly.promising(e.add) instanceof Function,
  ]);
});

export const endlessLoop = mutationGeneric({
  args: {},
  handler: async () => {
    exports(wasm.loop).spin();
    return answer("returned");
  },
});

export const endlessLoopCaught = query(() => {
  try {
    exports(wasm.loop).spin();
  } catch {
    return "caught";
  }
  return "returned";
});

export const endlessLoopFromImport = mutation(() => {
  const e = exports(wasm.reenter, {
    env: {
      outer: () => {
        for (;;) {
          // JavaScript inside a call from WebAssembly, which the limit ends too.
        }
      },
    },
  });
  return e.start(1);
});

export const longLoop = query(() => exports(wasm.loop).count(1_000_000));

export const moduleStateAcrossCalls = query(() => {
  const e = exports(wasm.globals);
  e.i.value = e.i.value + 1;
  return e.i.value;
});

export const growthAcrossCalls = query(() => {
  const log: unknown[] = [];
  let held: ArrayBuffer | undefined;
  let view: Uint8Array | undefined;
  const e: Record<string, any> = exports(wasm.grower, {
    env: {
      cb: () => {
        log.push(["held", held?.byteLength, view?.length]);
        held = e.memory.buffer;
        log.push(["now", held?.byteLength, new Uint8Array(loose(held))[70000]]);
        new Uint8Array(loose(held))[70000] = 6;
        log.push(["grown", e.grow(1)]);
        log.push(["detached", held?.byteLength]);
        new Uint8Array(e.memory.buffer)[140000] = 8;
      },
    },
  });
  held = e.memory.buffer;
  view = new Uint8Array(loose(held));
  log.push(["first", e.growThenCall()]);
  log.push(["after", held?.byteLength, e.memory.buffer.byteLength]);
  held = e.memory.buffer;
  view = new Uint8Array(loose(held));
  log.push(["second", e.callThenLoad()]);
  log.push(["end", held?.byteLength, view.length, e.memory.buffer.byteLength]);
  return log;
});
