// `Blob`, `File` and `FormData` as Convex's runtime defines them: parts, sizes, types, slices,
// reading, streams, layout and errors.
import { each, query } from "./lib.ts";

const read = async (blob: Blob): Promise<number[]> => [...new Uint8Array(await blob.arrayBuffer())];

export const blobParts = query(() =>
  each([
    () => {
      const blob = new Blob(["héllo", new Uint8Array([1, 2]), new Uint16Array([0x0102]).buffer]);
      return [blob.size, blob.type, Object.keys(blob), JSON.stringify(blob)];
    },
    async () =>
      read(
        new Blob(["ab", new Blob(["cd"]), new DataView(new Uint8Array([9, 8, 7]).buffer, 1, 1)]),
      ),
    async () => new Blob(["x", "y"]).text(),
    async () => new Blob().text(),
    () => [
      new Blob(undefined).size,
      new Blob(null as unknown as BlobPart[]).size,
      new Blob([], undefined).type,
    ],
    () => new Blob([null as unknown as string]),
    () => new Blob([undefined as unknown as string]),
    () => new Blob(5 as unknown as BlobPart[]),
    () => new Blob("ab" as unknown as BlobPart[]).size,
  ]),
);

export const blobNumberPart = query(() => each([() => new Blob([123 as unknown as string])]));

export const blobObjectPart = query(() => each([() => new Blob([{} as unknown as string])]));

export const blobOptions = query(() =>
  each([
    () => new Blob([], "x" as unknown as BlobPropertyBag),
    () => new Blob([], 5 as unknown as BlobPropertyBag),
    () => new Blob([], null as unknown as BlobPropertyBag).size,
    () => new Blob([], { endings: "weird" as EndingType }),
    async () => new Blob(["a\r\nb\rc\n"], { endings: "native" }).text(),
    async () => new Blob(["a\r\nb"], { endings: "transparent" }).text(),
    () => new Blob([], { type: 7 as unknown as string }).type,
    () => new Blob([], { type: Symbol("t") as unknown as string }),
    () => new Blob([Symbol("p") as unknown as string]),
    () => new Blob({} as unknown as BlobPart[]),
    () => new Blob({ length: 1, 0: "a" } as unknown as BlobPart[]),
    async () => new Blob(new Set(["s", "t"]) as unknown as BlobPart[]).text(),
    () => new Blob([new SharedArrayBuffer(2)] as unknown as BlobPart[]),
    () => new Blob([new Uint8Array(new SharedArrayBuffer(2))] as unknown as BlobPart[]),
    async () =>
      new Blob([
        true as unknown as string,
        null as unknown as string,
        undefined as unknown as string,
      ]).text(),
    () => new Blob([]).slice(0, 0, 5 as unknown as string).type,
  ]),
);

export const blobTypes = query(() =>
  each([
    () => new Blob([], { type: "Text/HTML" }).type,
    () => new Blob([], { type: "text/plain; charset=UTF-8" }).type,
    () => new Blob([], { type: "tëxt" }).type,
    () => new Blob([], { type: "a\u0001b" }).type,
    () => new Blob([], { type: "" }).type,
    () => new Blob([], { type: undefined }).type,
    () => new Blob([], { endings: "native" }).size,
  ]),
);

export const blobSlices = query(() =>
  each([
    async () => {
      const blob = new Blob(["abc", "def", "ghi"]);
      return [
        await blob.slice().text(),
        await blob.slice(2).text(),
        await blob.slice(2, 7).text(),
        await blob.slice(-4).text(),
        await blob.slice(-4, -1).text(),
        await blob.slice(5, 2).text(),
        await blob.slice(100).text(),
        blob.slice(1, 4, "Text/X").type,
        blob.slice(1, 4).type,
        blob.slice(1, 4).size,
      ];
    },
    async () => new Blob([new Blob(["ab"]), "cd", new Blob(["ef"])]).slice(1, 5).text(),
    async () => {
      const typed = new Blob(["abc"], { type: "text/plain" });
      return [typed.slice(0, 1).type, typed.slice(0, 1, undefined).type];
    },
  ]),
);

export const blobStreams = query(() =>
  each([
    async () => {
      const reader = new Blob(["ab", "", "cd"]).stream().getReader();
      const chunks: number[][] = [];
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        chunks.push([...value]);
      }
      return chunks;
    },
    async () => {
      const chunks: number[] = [];
      for await (const chunk of new Blob([
        "xyz",
      ]).stream() as unknown as AsyncIterable<Uint8Array>) {
        chunks.push(chunk.length);
      }
      return chunks;
    },
    () => {
      const stream = new Blob(["q"]).stream();
      return [
        Object.prototype.toString.call(stream),
        stream instanceof ReadableStream,
        stream.locked,
      ];
    },
  ]),
);

export const blobShape = query(() =>
  each([
    () => [
      String(new Blob()),
      Object.prototype.toString.call(new Blob()),
      Object.getOwnPropertyNames(Blob.prototype),
      Object.getOwnPropertyNames(Blob).sort(),
      (new Blob(["ab"], { type: "x/y" }) as unknown as { inspect(): string }).inspect(),
    ],
    () => {
      const blob = new Blob(["a"]);
      const parts = (blob as unknown as { _parts: object[] })._parts;
      return [parts.length, Object.keys(parts[0] ?? {}), JSON.stringify(parts)];
    },
  ]),
);

export const files = query(() =>
  each([
    () => {
      const file = new File(["abc"], "notes.txt", { type: "Text/Plain", lastModified: 42 });
      return [
        file.name,
        file.size,
        file.type,
        file.lastModified,
        file instanceof Blob,
        String(file),
        Object.keys(file),
        Object.getOwnPropertyNames(File.prototype),
      ];
    },
    () => {
      const file = new File([], 7 as unknown as string);
      return [file.name, typeof file.lastModified];
    },
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    () => (new (File as any)() as File).name,
    async () => new File(["one", "two"], "f").slice(2, 4).text(),
    () => (new File(["x"], "f") as unknown as { inspect(): string }).inspect(),
    () => new File([], "f", { lastModified: "soon" as unknown as number }).lastModified,
  ]),
);

export const formData = query(() =>
  each([
    () => {
      const form = new FormData();
      form.append("a", "1");
      form.append("b", "2");
      form.append("a", "3");
      return [
        form.get("a"),
        form.getAll("a"),
        form.has("b"),
        form.has("c"),
        form.get("c"),
        [...form.keys()],
        [...form.values()],
        [...form.entries()],
        [...form],
        Object.keys(form),
        String(form),
      ];
    },
    () => {
      const form = new FormData();
      form.append(1 as unknown as string, 2 as unknown as string);
      return [form.get(1 as unknown as string), form.get("1"), typeof [...form.keys()][0]];
    },
    () => {
      const form = new FormData();
      form.append("a", "1");
      form.append("b", "2");
      form.set("a", "9");
      form.set("c", "3");
      form.delete("b");
      return [...form];
    },
    () => {
      const form = new FormData();
      form.append("blob", new Blob(["xy"], { type: "text/x" }));
      form.append("named", new Blob(["z"]), "z.bin");
      form.append("file", new File(["f"], "orig.txt", { type: "a/b" }));
      form.append("renamed", new File(["f"], "orig.txt"), "new.txt");
      form.set("set", new Blob(["s"], { type: "t/t" }));
      return [...form].map(([key, value]) =>
        value instanceof File
          ? [key, value.name, value.type, value.size, value instanceof File]
          : [key, value],
      );
    },
    () => {
      const form = new FormData();
      const seen: unknown[] = [];
      form.append("k", "v");
      form.forEach(function (this: unknown, value, key, parent) {
        seen.push([value, key, parent === form, this]);
      }, "arg");
      return seen;
    },
    () => [
      Object.getOwnPropertyNames(FormData.prototype),
      Object.prototype.toString.call(new FormData()),
    ],
  ]),
);
