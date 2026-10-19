// Every method and accessor of the web classes Convex's runtime defines, called on a fresh
// instance with a matrix of arguments: what it answers, or the text of what it throws.
import { portable, query } from "./lib.ts";

type Factory = () => unknown;

const ARGUMENTS: Array<[string, unknown[]]> = [
  ["none", []],
  ["undefined", [undefined]],
  ["null", [null]],
  ["object", [{}]],
  ["string", ["x"]],
  ["url", ["http://a.test/p"]],
  ["number", [1]],
  ["negative", [-1]],
  ["array", [[]]],
  ["pairs", [[["a", "b"]]]],
  ["symbol", [Symbol("s")]],
  ["two strings", ["a", "b"]],
  ["string and number", ["a", 1]],
  ["number and string", [1, "a"]],
  ["three", ["a", "b", "c"]],
];

const describe = (value: unknown, depth = 0): string => {
  if (value === null) return "null";
  const type = typeof value;
  if (type === "string") return JSON.stringify(value);
  if (type === "number" || type === "boolean" || type === "undefined") return String(value);
  if (type === "bigint") return `${String(value)}n`;
  if (type === "symbol") return String(value);
  if (type === "function") return "function";
  const tag = Object.prototype.toString.call(value);
  if (depth > 1) return tag;
  if (value instanceof ArrayBuffer) return `${tag} ${value.byteLength}`;
  if (ArrayBuffer.isView(value)) {
    return `${tag} ${Array.from(new Uint8Array(value.buffer, value.byteOffset, value.byteLength))}`;
  }
  if (Array.isArray(value)) return `[${value.map((item) => describe(item, depth + 1)).join(",")}]`;
  if (value instanceof Error) return `${value.name}: ${portable(value.message)}`;
  if (
    typeof (value as { next?: unknown }).next === "function" &&
    typeof (value as Iterable<unknown>)[Symbol.iterator] === "function"
  ) {
    return `${tag} ${describe(Array.from(value as Iterable<unknown>), depth + 1)}`;
  }
  const keys = Object.keys(value as object).filter((key) => key !== "_lastModified");
  return `${tag} {${keys.map((key) => `${key}:${describe((value as Record<string, unknown>)[key], depth + 1)}`).join(",")}}`;
};

const settle = async (value: unknown): Promise<string> => {
  if (!(value instanceof Promise)) return `ok ${describe(value)}`;
  let state = "pending";
  value.then(
    (result) => {
      state = `resolved ${describe(result)}`;
    },
    (error: unknown) => {
      state = `rejected ${error instanceof Error ? `${error.name}: ${portable(error.message)}` : describe(error)}`;
    },
  );
  for (let tick = 0; tick < 40 && state === "pending"; tick += 1) await null;
  return `promise ${state}`;
};

const outcome = async (probe: () => unknown): Promise<string> => {
  try {
    return await settle(probe());
  } catch (error) {
    if (error instanceof Error) return `threw ${error.name}: ${portable(error.message)}`;
    return `threw ${describe(error)}`;
  }
};

const members = (prototype: object): Array<[string, PropertyDescriptor]> =>
  Reflect.ownKeys(prototype)
    .filter((key) => key !== "constructor")
    .map((key): [string, PropertyDescriptor | undefined] => [
      String(key),
      Object.getOwnPropertyDescriptor(prototype, key),
    ])
    .filter((entry): entry is [string, PropertyDescriptor] => entry[1] !== undefined)
    .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));

const statics = (constructor: object): Array<[string, PropertyDescriptor]> =>
  members(constructor).filter(([name]) => !["length", "name", "prototype"].includes(name));

/** Each member of `constructor`'s prototype, called on a fresh instance with each argument list. */
const matrix = async (
  label: string,
  constructor: { prototype: object },
  fresh: Factory,
  skip: string[] = [],
): Promise<Record<string, string>> => {
  const out: Record<string, string> = {};
  for (const [name, descriptor] of members(constructor.prototype)) {
    if (skip.includes(name)) continue;
    if (descriptor.get !== undefined) {
      out[`${label}.${name}`] = await outcome(() =>
        Reflect.apply(descriptor.get as () => unknown, fresh(), []),
      );
      if (descriptor.set !== undefined) {
        for (const [args, list] of ARGUMENTS.slice(0, 7)) {
          out[`${label}.${name}=(${args})`] = await outcome(() => {
            const target = fresh();
            Reflect.apply(descriptor.set as (value: unknown) => void, target, list.slice(0, 1));
            return Reflect.apply(descriptor.get as () => unknown, target, []);
          });
        }
      }
      continue;
    }
    if (typeof descriptor.value !== "function") continue;
    for (const [args, list] of ARGUMENTS) {
      out[`${label}.${name}(${args})`] = await outcome(() =>
        Reflect.apply(descriptor.value as (...rest: unknown[]) => unknown, fresh(), list),
      );
    }
  }
  return out;
};

const staticMatrix = async (
  label: string,
  constructor: object,
  skip: string[] = [],
): Promise<Record<string, string>> => {
  const out: Record<string, string> = {};
  for (const [name, descriptor] of statics(constructor)) {
    if (skip.includes(name) || typeof descriptor.value !== "function") continue;
    for (const [args, list] of ARGUMENTS) {
      out[`${label}.${name}(${args})`] = await outcome(() =>
        Reflect.apply(descriptor.value as (...rest: unknown[]) => unknown, constructor, list),
      );
    }
  }
  return out;
};

const construct = async (
  label: string,
  constructor: new (...args: unknown[]) => unknown,
): Promise<Record<string, string>> => {
  const out: Record<string, string> = {};
  for (const [args, list] of ARGUMENTS) {
    out[`new ${label}(${args})`] = await outcome(() => new constructor(...list));
  }
  return out;
};

const merge = async (...parts: Array<Promise<Record<string, string>>>) =>
  Object.assign({}, ...(await Promise.all(parts)));

export const url = query(() =>
  merge(
    matrix("URL", URL, () => new URL("https://u:p@h.test:81/a/b?x=1&y=2#f")),
    matrix("URLSearchParams", URLSearchParams, () => new URLSearchParams("a=1&b=2&a=3")),
    staticMatrix("URL", URL),
    construct("URL", URL as never),
    construct("URLSearchParams", URLSearchParams as never),
  ),
);

export const headers = query(() =>
  merge(
    matrix("Headers", Headers, () => new Headers({ a: "b", c: "d" })),
    construct("Headers", Headers as never),
  ),
);

export const request = query(() =>
  merge(
    matrix(
      "Request",
      Request,
      () => new Request("http://a.test/p", { method: "POST", body: "hi" }),
      [
        "destination",
        "referrer",
        "referrerPolicy",
        "mode",
        "credentials",
        "cache",
        "redirect",
        "integrity",
        "keepalive",
        "isReloadNavigation",
        "isHistoryNavigation",
        "duplex",
      ],
    ),
    construct("Request", Request as never),
  ),
);

export const response = query(() =>
  merge(
    matrix("Response", Response, () => new Response("hi", { status: 201, statusText: "Made" })),
    staticMatrix("Response", Response),
    construct("Response", Response as never),
  ),
);

export const formData = query(() =>
  merge(
    matrix("FormData", FormData, () => {
      const form = new FormData();
      form.append("a", "1");
      form.append("a", "2");
      form.append("f", new Blob(["x"]), "n.txt");
      return form;
    }),
    construct("FormData", FormData as never),
  ),
);

export const blob = query(() =>
  merge(
    matrix("Blob", Blob, () => new Blob(["héllo"], { type: "text/plain" })),
    matrix(
      "File",
      File,
      () => new File(["héllo"], "n.txt", { type: "text/plain", lastModified: 5 }),
    ),
    construct("Blob", Blob as never),
    construct("File", File as never),
  ),
);

export const events = query(() =>
  merge(
    matrix("Event", Event, () => new Event("e", { cancelable: true }), ["timeStamp"]),
    matrix("EventTarget", EventTarget, () => new EventTarget()),
    matrix("AbortController", AbortController, () => new AbortController()),
    matrix("AbortSignal", AbortSignal, () => new AbortController().signal),
    staticMatrix("AbortSignal", AbortSignal, ["timeout"]),
    construct("Event", Event as never),
    construct("EventTarget", EventTarget as never),
    construct("AbortController", AbortController as never),
    construct("AbortSignal", AbortSignal as never),
    matrix("DOMException", DOMException, () => new DOMException("m", "AbortError")),
    construct("DOMException", DOMException as never),
  ),
);

export const text = query(() =>
  merge(
    matrix("TextEncoder", TextEncoder, () => new TextEncoder()),
    matrix("TextDecoder", TextDecoder, () => new TextDecoder()),
    matrix("TextEncoderStream", TextEncoderStream, () => new TextEncoderStream(), ["inspect"]),
    matrix("TextDecoderStream", TextDecoderStream, () => new TextDecoderStream(), ["inspect"]),
    construct("TextEncoder", TextEncoder as never),
    construct("TextDecoder", TextDecoder as never),
    construct("TextEncoderStream", TextEncoderStream as never),
    construct("TextDecoderStream", TextDecoderStream as never),
  ),
);

export const streams = query(() =>
  merge(
    matrix("ReadableStream", ReadableStream, () => new ReadableStream()),
    matrix("WritableStream", WritableStream, () => new WritableStream()),
    matrix("TransformStream", TransformStream, () => new TransformStream(), [
      "readable",
      "writable",
    ]),
    matrix("ReadableStreamDefaultReader", ReadableStreamDefaultReader, () =>
      new ReadableStream().getReader(),
    ),
    matrix("WritableStreamDefaultWriter", WritableStreamDefaultWriter, () =>
      new WritableStream().getWriter(),
    ),
    construct("ReadableStream", ReadableStream as never),
    construct("WritableStream", WritableStream as never),
    construct("TransformStream", TransformStream as never),
    construct("ReadableStreamDefaultReader", ReadableStreamDefaultReader as never),
    construct("WritableStreamDefaultWriter", WritableStreamDefaultWriter as never),
    construct("CountQueuingStrategy", CountQueuingStrategy as never),
    construct("ByteLengthQueuingStrategy", ByteLengthQueuingStrategy as never),
  ),
);

export const misc = query(() =>
  merge(
    matrix("WeakRef", WeakRef, () => new WeakRef({})),
    matrix("FinalizationRegistry", FinalizationRegistry, () => new FinalizationRegistry(() => {})),
    construct("WeakRef", WeakRef as never),
    construct("FinalizationRegistry", FinalizationRegistry as never),
    matrix(
      "AsyncLocalStorage",
      AsyncLocalStorage as never,
      () => new AsyncLocalStorage(),
    ),
    staticMatrix("AsyncLocalStorage", AsyncLocalStorage as never),
    construct("AsyncLocalStorage", AsyncLocalStorage as never),
    construct("AsyncResource", AsyncResource as never),
    matrix("AsyncResource", AsyncResource as never, () => new AsyncResource("t")),
  ),
);

declare const AsyncLocalStorage: new () => { prototype: object };
declare const AsyncResource: new (type: string) => object;

export const performanceObjects = query(() =>
  merge(
    matrix("Performance", Performance, () => performance, ["now", "timeOrigin", "toJSON"]),
    construct("Performance", Performance as never),
    construct("PerformanceEntry", PerformanceEntry as never),
    construct("PerformanceMark", PerformanceMark as never),
    construct("PerformanceMeasure", PerformanceMeasure as never),
    construct("PerformanceObserver", PerformanceObserver as never),
  ),
);

export const functions = query(() =>
  merge(
    (async () => {
      const out: Record<string, string> = {};
      const calls: Array<[string, (...args: unknown[]) => unknown]> = [
        ["structuredClone", structuredClone as never],
        ["clearTimeout", clearTimeout as never],
        ["clearInterval", clearInterval as never],
        ["atob", atob as never],
        ["btoa", btoa as never],
        ["fetch", fetch as never],
        [
          "crypto.getRandomValues",
          (...args) => crypto.getRandomValues(args[0] as never).constructor.name,
        ],
        [
          "crypto.subtle.digest",
          (...args) => crypto.subtle.digest(args[0] as never, args[1] as never),
        ],
        [
          "performance.mark",
          (...args) => performance.mark(args[0] as never, args[1] as never).name,
        ],
        [
          "performance.measure",
          (...args) => performance.measure(args[0] as never, args[1] as never).name,
        ],
        ["console.log", () => undefined],
      ];
      for (const [name, call] of calls) {
        for (const [args, list] of ARGUMENTS) {
          out[`${name}(${args})`] = await outcome(() => call(...list));
        }
      }
      return out;
    })(),
  ),
);

const VALUES: Array<[string, unknown]> = [
  ["undefined", undefined],
  ["null", null],
  ["empty", {}],
  ["list", []],
  ["blank", ""],
  ["text", "abc"],
  ["one", 1],
  ["nan", Number.NaN],
  ["true", true],
  ["symbol", Symbol("s")],
  [
    "bad",
    {
      toString: () => {
        throw new RangeError("boom");
      },
    },
  ],
  ["fn", () => 1],
];

const PAIRS: Array<[string, unknown[]]> = VALUES.flatMap(([a, x]) =>
  VALUES.map(([b, y]): [string, unknown[]] => [`${a},${b}`, [x, y]]),
);

const pairMatrix = async (
  label: string,
  constructor: { prototype: object },
  fresh: Factory,
  skip: string[] = [],
): Promise<Record<string, string>> => {
  const out: Record<string, string> = {};
  for (const [name, descriptor] of members(constructor.prototype)) {
    if (skip.includes(name) || typeof descriptor.value !== "function") continue;
    for (const [args, list] of PAIRS) {
      out[`${label}.${name}(${args})`] = await outcome(() =>
        Reflect.apply(descriptor.value as (...rest: unknown[]) => unknown, fresh(), list),
      );
    }
  }
  return out;
};

const pairConstruct = async (
  label: string,
  constructor: new (...args: unknown[]) => unknown,
): Promise<Record<string, string>> => {
  const out: Record<string, string> = {};
  for (const [args, list] of PAIRS) {
    out[`new ${label}(${args})`] = await outcome(() => new constructor(...list));
  }
  return out;
};

export const pairsWeb = query(() =>
  merge(
    pairConstruct("URL", URL as never),
    pairConstruct("URLSearchParams", URLSearchParams as never),
    pairConstruct("Headers", Headers as never),
    pairConstruct("Request", Request as never),
    pairConstruct("Response", Response as never),
    pairConstruct("Blob", Blob as never),
    pairConstruct("Event", Event as never),
    pairConstruct("TextDecoder", TextDecoder as never),
    pairConstruct("DOMException", DOMException as never),
    pairConstruct("WeakRef", WeakRef as never),
    pairConstruct("FinalizationRegistry", FinalizationRegistry as never),
    pairConstruct("ReadableStream", ReadableStream as never),
    pairConstruct("WritableStream", WritableStream as never),
    pairConstruct("TransformStream", TransformStream as never),
    pairConstruct("CountQueuingStrategy", CountQueuingStrategy as never),
    pairConstruct("ByteLengthQueuingStrategy", ByteLengthQueuingStrategy as never),
  ),
);

export const pairsMethods = query(() =>
  merge(
    pairMatrix("URL", URL, () => new URL("https://u:p@h.test:81/a/b?x=1&y=2#f")),
    pairMatrix("URLSearchParams", URLSearchParams, () => new URLSearchParams("a=1&b=2&a=3")),
    pairMatrix("Headers", Headers, () => new Headers({ a: "b", c: "d" })),
    pairMatrix("TextEncoder", TextEncoder, () => new TextEncoder()),
    pairMatrix("TextDecoder", TextDecoder, () => new TextDecoder()),
    pairMatrix("Blob", Blob, () => new Blob(["héllo"], { type: "text/plain" })),
    pairMatrix("EventTarget", EventTarget, () => new EventTarget()),
    pairMatrix("AbortSignal", AbortSignal, () => new AbortController().signal),
    pairMatrix("AbortController", AbortController, () => new AbortController()),
    pairMatrix("FormData", FormData, () => new FormData()),
    pairMatrix("Response", Response, () => new Response("hi")),
    pairMatrix(
      "Request",
      Request,
      () => new Request("http://a.test/p", { method: "POST", body: "hi" }),
      [
        "destination",
        "referrer",
        "referrerPolicy",
        "mode",
        "credentials",
        "cache",
        "redirect",
        "integrity",
        "keepalive",
        "isReloadNavigation",
        "isHistoryNavigation",
        "duplex",
      ],
    ),
    pairMatrix("Performance", Performance, () => performance, ["now", "timeOrigin", "toJSON"]),
  ),
);

const temporal = (): Record<string, any> => Reflect.get(globalThis, "Temporal") as never;

export const pairsTemporal = query(async () => {
  const T = temporal();
  const instances: Array<
    [string, { prototype: object }, Factory, new (...args: unknown[]) => unknown]
  > = [
    ["Instant", T.Instant, () => new T.Instant(1_700_000_000_000_000_000n), T.Instant],
    ["PlainDate", T.PlainDate, () => new T.PlainDate(2024, 2, 29), T.PlainDate],
    ["PlainTime", T.PlainTime, () => new T.PlainTime(13, 45, 12), T.PlainTime],
    [
      "PlainDateTime",
      T.PlainDateTime,
      () => new T.PlainDateTime(2024, 2, 29, 13, 45),
      T.PlainDateTime,
    ],
    ["PlainYearMonth", T.PlainYearMonth, () => new T.PlainYearMonth(2024, 2), T.PlainYearMonth],
    ["PlainMonthDay", T.PlainMonthDay, () => new T.PlainMonthDay(2, 29), T.PlainMonthDay],
    ["Duration", T.Duration, () => new T.Duration(1, 2, 3, 4, 5, 6), T.Duration],
    [
      "ZonedDateTime",
      T.ZonedDateTime,
      () => new T.ZonedDateTime(1_700_000_000_000_000_000n, "UTC"),
      T.ZonedDateTime,
    ],
  ];
  const out: Record<string, string> = {};
  for (const [label, constructor, fresh, make] of instances) {
    Object.assign(out, await pairMatrix(label, constructor, fresh, ["toLocaleString"]));
    Object.assign(out, await pairConstruct(label, make));
    Object.assign(out, await staticMatrix(label, make));
  }
  return out;
});
