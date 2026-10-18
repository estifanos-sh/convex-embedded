// `TextEncoder`, `TextDecoder`, their streams, `atob` and `btoa`: encodings, labels, streaming,
// coercion, errors and the classes' shapes.
import { action, each, query } from "./lib.ts";

const bytes = (view: Uint8Array): number[] => Array.from(view);

export const encoderShape = query(() => {
  const encoder = new TextEncoder();
  const proto = Object.getPrototypeOf(encoder);
  return [
    encoder.encoding,
    String(encoder),
    Object.prototype.toString.call(encoder),
    Reflect.ownKeys(encoder).length,
    Reflect.ownKeys(proto).map(String),
    TextEncoder.length,
    TextEncoder.name,
    proto.encode.length,
    proto.encodeInto.length,
    Object.getOwnPropertyDescriptor(proto, Symbol.toStringTag),
    typeof Object.getOwnPropertyDescriptor(proto, "encoding")?.get,
  ];
});

export const decoderShape = query(() => {
  const decoder = new TextDecoder();
  const proto = Object.getPrototypeOf(decoder);
  return [
    [decoder.encoding, decoder.fatal, decoder.ignoreBOM],
    String(decoder),
    Reflect.ownKeys(decoder).length,
    Reflect.ownKeys(proto).map(String),
    TextDecoder.length,
    TextDecoder.name,
    proto.decode.length,
    JSON.stringify(decoder),
  ];
});

export const globalsShape = query(() =>
  ["atob", "btoa", "TextEncoder", "TextDecoder", "TextDecoderStream", "TextEncoderStream"].map(
    (name) => {
      const descriptor = Object.getOwnPropertyDescriptor(globalThis, name);
      return [
        name,
        descriptor?.enumerable,
        descriptor?.writable,
        descriptor?.configurable,
        typeof descriptor?.value,
        descriptor?.value?.name,
        descriptor?.value?.length,
      ];
    },
  ),
);

export const encode = query(() =>
  each([
    () => bytes(new TextEncoder().encode("héllo 𝓽")),
    () => bytes(new TextEncoder().encode()),
    () => bytes(new TextEncoder().encode(undefined)),
    () => bytes(new TextEncoder().encode("a\ud800b\udc00")),
    () => bytes(new TextEncoder().encode(12.5 as unknown as string)),
    () => bytes(new TextEncoder().encode({ toString: () => "obj" } as unknown as string)),
    () => bytes(new TextEncoder().encode([1, 2] as unknown as string)),
    () => bytes(new TextEncoder().encode(true as unknown as string)),
    () => new TextEncoder().encode("ab").buffer.byteLength,
    () => new TextEncoder().encode("ab") instanceof Uint8Array,
    () => bytes(new TextEncoder().encode(null as unknown as string)),
    () => bytes(new TextEncoder().encode(Object.create(null))),
  ]),
);

export const encodeInto = query(() =>
  each([
    () => {
      const dest = new Uint8Array(5);
      return [new TextEncoder().encodeInto("abc", dest), bytes(dest)];
    },
    () => {
      const dest = new Uint8Array(5);
      return [new TextEncoder().encodeInto("é€𝓽", dest), bytes(dest)];
    },
    () => {
      const dest = new Uint8Array(3);
      return [new TextEncoder().encodeInto("\udc00\ud800", dest), bytes(dest)];
    },
    () => {
      const dest = new Uint8Array(0);
      return [new TextEncoder().encodeInto("abc", dest), bytes(dest)];
    },
    () => {
      const dest = new Uint8Array(new ArrayBuffer(8), 2, 4);
      return [new TextEncoder().encodeInto("wxyz!", dest), bytes(new Uint8Array(dest.buffer))];
    },
    () => {
      const dest = new Uint8Array(4);
      Object.defineProperty(dest, "length", { value: 2 });
      return [new TextEncoder().encodeInto("abcd", dest), bytes(dest)];
    },
    () => new TextEncoder().encodeInto("abc", undefined as unknown as Uint8Array),
    () => new TextEncoder().encodeInto(5 as unknown as string, new Uint8Array(4)),
  ]),
);

export const labels = query(() =>
  [
    "utf-8",
    "UTF8",
    "  unicode-1-1-utf-8 ",
    "latin1",
    "ascii",
    "iso-8859-2",
    "windows-1251",
    "utf-16",
    "utf-16be",
    "UTF-16LE",
    "shift_jis",
    "sjis",
    "euc-jp",
    "iso-2022-jp",
    "gbk",
    "gb18030",
    "big5",
    "euc-kr",
    "koi8-r",
    "macintosh",
    "x-user-defined",
    "replacement",
    "iso-2022-kr",
    "Foo",
    "",
  ].map((label) => {
    try {
      return new TextDecoder(label).encoding;
    } catch (error) {
      return error instanceof Error ? [error.constructor.name, error.name, error.message] : 0;
    }
  }),
);

export const labelErrors = query(() =>
  each([
    () => new TextDecoder(undefined).encoding,
    () => new TextDecoder(null as unknown as string).encoding,
    () => new TextDecoder(8 as unknown as string).encoding,
    () => {
      try {
        new TextDecoder("nope");
        return "constructed";
      } catch (error) {
        return [
          error instanceof DOMException,
          error instanceof Error,
          error instanceof RangeError,
          Object.prototype.toString.call(error),
          (error as DOMException).name,
          (error as DOMException).message,
          (error as DOMException).code,
        ];
      }
    },
  ]),
);

export const options = query(() =>
  each([
    () => {
      const d = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
      return [d.fatal, d.ignoreBOM];
    },
    () => {
      const d = new TextDecoder("utf-8", {
        fatal: 1,
        ignoreBOM: "yes",
      } as unknown as TextDecoderOptions);
      return [d.fatal, d.ignoreBOM];
    },
    () => {
      const d = new TextDecoder("utf-8", { fatal: 0 } as unknown as TextDecoderOptions);
      return [d.fatal, d.ignoreBOM];
    },
    () => new TextDecoder("utf-8", undefined).fatal,
    () => new TextDecoder("utf-8", null as unknown as TextDecoderOptions).fatal,
  ]),
);

export const decode = query(() => {
  const d = new TextDecoder();
  return each([
    () => d.decode(new Uint8Array([104, 105, 0xe2, 0x82, 0xac])),
    () => d.decode(new Uint8Array([0xff, 0x61, 0xc3])),
    () => d.decode(new Uint8Array([0xef, 0xbb, 0xbf, 0x61])),
    () =>
      new TextDecoder("utf-8", { ignoreBOM: true }).decode(
        new Uint8Array([0xef, 0xbb, 0xbf, 0x61]),
      ),
    () => new TextDecoder("utf-8", { fatal: true }).decode(new Uint8Array([0xff])),
    () => new TextDecoder("utf-8", { fatal: true }).decode(new Uint8Array([0x61, 0x62])),
    () => d.decode(new Uint8Array([65, 66, 67, 68]).subarray(1, 3)),
    () => d.decode(new Uint16Array([0x6261, 0x6463])),
    () => d.decode(new DataView(new Uint8Array([120, 121]).buffer)),
    () => d.decode(new Uint8Array([97, 98]).buffer),
    () => d.decode(),
    () => d.decode(undefined),
    () => d.decode(null as unknown as Uint8Array),
    () => d.decode("abc" as unknown as Uint8Array),
    () => d.decode(3 as unknown as Uint8Array),
    () => d.decode([72, 73] as unknown as Uint8Array),
    () => d.decode({} as unknown as Uint8Array),
    () => d.decode(new Uint8Array([97]), undefined),
    () => d.decode(new Uint8Array([97]), null as unknown as TextDecodeOptions),
  ]);
});

export const decodeEncodings = query(() =>
  each([
    () => new TextDecoder("latin1").decode(new Uint8Array([0x80, 0xe9, 0xff])),
    () => new TextDecoder("ascii").decode(new Uint8Array([0x89, 0x95])),
    () => new TextDecoder("utf-16le").decode(new Uint8Array([0xff, 0xfe, 0x61, 0x00, 0x3d, 0xd8])),
    () => new TextDecoder("utf-16be").decode(new Uint8Array([0x00, 0x61, 0x00])),
    () => new TextDecoder("shift_jis").decode(new Uint8Array([0x82, 0xa0, 0x82])),
    () =>
      new TextDecoder("iso-2022-jp").decode(
        new Uint8Array([0x1b, 0x24, 0x42, 0x24, 0x22, 0x1b, 0x28, 0x42]),
      ),
    () => new TextDecoder("x-user-defined").decode(new Uint8Array([0x41, 0x80, 0xff])),
    () => new TextDecoder("gb18030").decode(new Uint8Array([0x81, 0x30, 0x81, 0x30])),
    () => new TextDecoder("utf-16le", { fatal: true }).decode(new Uint8Array([0x61])),
  ]),
);

export const streaming = query(() => {
  const d = new TextDecoder();
  const out: unknown[] = [];
  for (let round = 0; round < 2; round += 1) {
    out.push(d.decode(new Uint8Array([0xf0, 0x9f]), { stream: true }));
    out.push(d.decode(new Uint8Array([0x98]), { stream: true }));
    out.push(d.decode(new Uint8Array([0x80, 0x61])));
  }
  out.push(d.decode(new Uint8Array([0xe2, 0x82]), { stream: true }));
  out.push(d.decode());
  out.push(d.decode(new Uint8Array([0xac])));
  out.push(d.decode(new Uint8Array([0xe2]), { stream: true }));
  out.push(d.decode(new Uint8Array([0x61])));
  const sixteen = new TextDecoder("utf-16le");
  out.push(sixteen.decode(new Uint8Array([0xff, 0xfe, 0x61]), { stream: true }));
  out.push(sixteen.decode(new Uint8Array([0x00, 0x62]), { stream: true }));
  out.push(sixteen.decode(new Uint8Array([0x00])));
  return out;
});

export const fatalStreaming = query(() => {
  const fatal = new TextDecoder("utf-8", { fatal: true });
  return each([
    () => fatal.decode(new Uint8Array([0xe2, 0x82]), { stream: true }),
    () => fatal.decode(new Uint8Array([0x61]), { stream: true }),
    () => fatal.decode(new Uint8Array([0x62])),
    () => fatal.decode(new Uint8Array([0xe2]), { stream: true }),
    () => fatal.decode(new Uint8Array([0x82])),
    () => fatal.decode(new Uint8Array([0x63])),
  ]);
});

// The streams' own fields print with their bundles' names (minified in Convex's), so the rows
// compare what precedes them.
export const streamInspect = query(() =>
  [new TextEncoderStream(), new TextDecoderStream("latin1", { ignoreBOM: true })].map((stream) => {
    const inspect: unknown = Reflect.get(stream, "inspect");
    const text = typeof inspect === "function" ? String(Reflect.apply(inspect, stream, [])) : "";
    return [typeof inspect, text.slice(0, text.indexOf(" readable: "))];
  }),
);

export const base64 = query(() =>
  each([
    () => btoa("hello world"),
    () => btoa(String.fromCharCode(0, 151, 255)),
    () => btoa(""),
    () => btoa({} as unknown as string),
    () => btoa(null as unknown as string),
    () => btoa(undefined as unknown as string),
    () => btoa("你好"),
    () => btoa("\ud800"),
    () => atob("aGVsbG8gd29ybGQ="),
    () => atob(" aGVs\tbG8g\nd29y\fbGQ= "),
    () => atob("Qx=="),
    () => atob("Qx="),
    () => atob("Qx"),
    () => atob(""),
    () => atob("AAA+AAA/"),
    () => atob("lw==").charCodeAt(0),
    () => atob(123 as unknown as string),
    () => atob(undefined as unknown as string),
    () => atob(null as unknown as string),
    () => atob("aGVsbG8gd29ybGQ=="),
    () => atob("aGVsbG8gd29ybGQ==="),
    () => atob("foobar!!"),
    () => atob("a"),
    () => atob("abcde"),
    () => atob("ab=c"),
    () => atob("aGVsbG 8gd29ybGQ="),
    () => atob("aGVs\vbG8="),
    () => atob("a-_b"),
  ]),
);

export const base64Errors = query(() =>
  each([
    () => (atob as unknown as () => string)(),
    () => (btoa as unknown as () => string)(),
    () => {
      try {
        atob("!!!!");
        return "decoded";
      } catch (error) {
        return [
          error instanceof DOMException,
          (error as DOMException).name,
          (error as DOMException).message,
          (error as DOMException).code,
        ];
      }
    },
    () => {
      try {
        btoa("Ā");
        return "encoded";
      } catch (error) {
        return [
          error instanceof DOMException,
          (error as DOMException).name,
          (error as DOMException).code,
        ];
      }
    },
  ]),
);

const drain = async <T>(stream: ReadableStream<T>): Promise<T[]> => {
  const reader = stream.getReader();
  const out: T[] = [];
  for (;;) {
    const { value, done } = await reader.read();
    if (done) return out;
    out.push(value);
  }
};

const encoderStreamRun = async () => {
  const stream = new TextEncoderStream();
  const writer = stream.writable.getWriter();
  const read = drain(stream.readable);
  for (const chunk of ["ab", "", "c\ud83d", "\ude00d", "\ud83d"]) await writer.write(chunk);
  await writer.close();
  return [
    stream.encoding,
    String(stream),
    Reflect.ownKeys(stream).length,
    Reflect.ownKeys(Object.getPrototypeOf(stream)).map(String),
    (await read).map((chunk) => bytes(chunk)),
  ];
};

export const encoderStream = query(encoderStreamRun);

const decoderStreamRun = async () => {
  const stream = new TextDecoderStream("utf-8");
  const writer = stream.writable.getWriter();
  const read = drain(stream.readable);
  for (const chunk of [[0x61, 0xe2], [0x82], [0xac, 0x62], [0xf0, 0x9f]]) {
    await writer.write(new Uint8Array(chunk));
  }
  await writer.close();
  return [
    [stream.encoding, stream.fatal, stream.ignoreBOM],
    String(stream),
    Reflect.ownKeys(stream).length,
    Reflect.ownKeys(Object.getPrototypeOf(stream)).map(String),
    TextDecoderStream.length,
    await read,
  ];
};

export const decoderStream = query(decoderStreamRun);

const settle = async (stream: TextDecoderStream, chunks: unknown[]): Promise<unknown[]> => {
  const writer = stream.writable.getWriter();
  const read = drain(stream.readable).catch((error: unknown) => `read ${String(error)}`);
  const written: unknown[] = [];
  for (const chunk of chunks) {
    written.push(
      await writer.write(chunk as never).then(
        () => "written",
        (error: unknown) => `write ${String(error)}`,
      ),
    );
  }
  written.push(
    await writer.close().then(
      () => "closed",
      (error: unknown) => `close ${String(error)}`,
    ),
  );
  return [written, await read];
};

const fatalStream = () =>
  settle(new TextDecoderStream("utf-8", { fatal: true }), [new Uint8Array([0x61, 0xff, 0x62])]);

const oddChunks = () =>
  settle(new TextDecoderStream(), ["text", 3, null, [104, 105], new Uint8Array([0xe2, 0x82])]);

export const decoderStreamErrors = query(() =>
  each([
    () => new TextDecoderStream("bogus").encoding,
    () => new TextDecoderStream(undefined).encoding,
    () => new TextDecoderStream(null as unknown as string).encoding,
    () => new TextDecoderStream("latin1", { fatal: true }).fatal,
    fatalStream,
    oddChunks,
  ]),
);

export const inAction = action(() => {
  const d = new TextDecoder();
  return [
    btoa("action"),
    d.decode(new TextEncoder().encode("ação")),
    d.decode(new Uint8Array([0xc3]), { stream: true }),
    d.decode(new Uint8Array([0xa7])),
  ];
});

export const opStrings = query(() => {
  const values: unknown[] = [
    null,
    undefined,
    1,
    1.5,
    NaN,
    true,
    1n,
    Symbol("s"),
    {},
    [],
    () => 1,
    async () => 1,
    function* generator() {},
    new Date(0),
    /x/,
    new Map(),
    new Set(),
    new WeakMap(),
    new WeakSet(),
    Promise.resolve(),
    new Uint8Array(1),
    new Int32Array(1),
    new Float64Array(1),
    new BigUint64Array(1),
    new ArrayBuffer(1),
    new DataView(new ArrayBuffer(1)),
    new String("x"),
    new Number(1),
    new Boolean(true),
    new Error("e"),
    Object.create(null),
  ];
  return values.map((value) => {
    try {
      return new TextEncoder().encodeInto(value as string, new Uint8Array(2));
    } catch (error) {
      return String(error);
    }
  });
});

export const base64Shape = query(() => [
  "prototype" in atob,
  "prototype" in btoa,
  (() => {
    try {
      return new (atob as unknown as new (x: string) => unknown)("YQ==");
    } catch (error) {
      return String(error);
    }
  })(),
  Object.getOwnPropertyNames(TextDecoder),
  Object.getOwnPropertyNames(TextEncoderStream),
]);

export const buffers = query(() =>
  each([
    () => {
      const dest = new Uint8Array(1);
      Object.defineProperty(dest, "length", { value: 64 });
      return new TextEncoder().encodeInto("abcd", dest);
    },
    () => {
      const view = new Uint8Array([65, 66, 67]);
      view.buffer.transfer();
      return new TextDecoder().decode(view);
    },
    () => {
      const buffer = new Uint8Array([65, 66, 67]).buffer;
      buffer.transfer();
      return new TextDecoder().decode(buffer);
    },
    () => new TextDecoder().decode(new Uint8Array(new SharedArrayBuffer(2)).fill(65)),
    () => {
      const shared = new SharedArrayBuffer(3);
      new Uint8Array(shared).set([97, 98, 99]);
      return new TextDecoder().decode(shared);
    },
  ]),
);
