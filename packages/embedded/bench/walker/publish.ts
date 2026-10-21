/**
 * The publish gates (docs/laws/pages.md, Cost): one watched answer of `n` rows, each naming a file,
 * is published and then published again with two rows changed, through the runtime's `Watch` over a
 * counting store. Each gate counts what the second publish spends at `n` and `10n`: the decodes of
 * the answer and the edit comparisons it makes while nothing reads its change, which stay one and
 * none; the bytes of the patch posted for it, which stay with the two changed rows; the characters spent building field names, which stay with the distinct names; and the
 * reads of file metadata, which stay one. Each is one `gate` line, as `run.ts --race scale` reads it.
 */
import { makeFunctionReference } from "convex/server";

import { Core } from "../../src/runtime/core";
import { Functions } from "../../src/runtime/described";
import { EmbeddedInvariantError } from "../../src/lib/error";
import type { StoreBinding } from "../../src/storage/binding";
import { Answers } from "../../src/runtime/answers";
import { Patch } from "../../src/runtime/patch";
import { Watch } from "../../src/runtime/watch";
import { Reader } from "../../src/lib/reader";
import { Writer } from "../../src/lib/writer";
import type { CallRequest, CoreAnswer } from "../../src/storage/call";
import type { FileMetadata, WatchHandler } from "../../src/storage/types";

interface Counts {
  decodes: number;
  compares: number;
  names: number;
  reads: number;
  bytes: number;
}

const unused = (): never => {
  throw new EmbeddedInvariantError("the publish gate's store serves only watches and files");
};

export class PublishCost {
  static async run(rows: number): Promise<Counts> {
    const counts: Counts = { decodes: 0, compares: 0, names: 0, reads: 0, bytes: 0 };
    let handler: WatchHandler | undefined;
    const store: StoreBinding = {
      clear: unused,
      flush: unused,
      close: unused,
      get identity(): never {
        return unused();
      },
      get mutation(): never {
        return unused();
      },
      get doc(): never {
        return unused();
      },
      get field(): never {
        return unused();
      },
      get id(): never {
        return unused();
      },
      get upload(): never {
        return unused();
      },
      get transfer(): never {
        return unused();
      },
      get schedule(): never {
        return unused();
      },
      get remote(): never {
        return unused();
      },
      get calls(): never {
        return unused();
      },
      get functions(): never {
        return unused();
      },
      get leader(): never {
        return unused();
      },
      watch: {
        open: (opened: WatchHandler) => {
          handler = opened;
          return 1;
        },
        close: () => undefined,
        scoped: () => undefined,
        commit: () => Promise.resolve(0),
      },
      file: {
        stage: unused,
        write: unused,
        open: unused,
        release: unused,
        read: (id: string) => {
          counts.reads += 1;
          return Promise.resolve(PublishCost.file(id));
        },
        readMany: (ids: readonly string[]) => {
          counts.reads += 1;
          return Promise.resolve(ids.map((id) => PublishCost.file(id)));
        },
      },
      blob: {
        write: unused,
        read: unused,
        url: {
          write: (file: FileMetadata) => Promise.resolve(`blob:${file.storageId}`),
          delete: () => undefined,
        },
      },
    };
    const core = new Core(store, { hash: "", tables: [] }, { functions: new Functions([]) });
    const watch = new Watch(core, new Answers(core), (): CallRequest => ({
      kind: "query",
      name: "q",
      args: new Uint8Array(),
      stand: { kind: "any" },
    }));
    watch.open(makeFunctionReference<"query">("watch:window"), {}, () => undefined);
    const publish = async (value: unknown): Promise<void> => {
      const answer: CoreAnswer = {
        kind: "returned",
        value: Writer.encode((out) => out.value(value), 1024),
      };
      await handler?.publish(1, answer);
    };
    const changed = [2, Math.floor(rows * 0.9)];
    await publish(PublishCost.answer(rows, []));
    const value: Reader["value"] = Reflect.get(Reader.prototype, "value");
    const edits = Patch.edits.bind(Patch);
    const from = String.fromCharCode;
    Reader.prototype.value = function (this: Reader) {
      counts.decodes += 1;
      return value.call(this);
    };
    Patch.edits = (previous, next) => {
      counts.compares += 1;
      return edits(previous, next);
    };
    String.fromCharCode = (...codes: number[]) => {
      counts.names += codes.length;
      return from(...codes);
    };
    counts.reads = 0;
    try {
      await publish(PublishCost.answer(rows, changed));
    } finally {
      Reader.prototype.value = value;
      Patch.edits = edits;
      String.fromCharCode = from;
    }
    const patch = Patch.between(PublishCost.answer(rows, []), PublishCost.answer(rows, changed));
    counts.bytes = JSON.stringify(patch).length;
    return counts;
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = 1_000;
    const small = await PublishCost.run(n);
    const large = await PublishCost.run(10 * n);
    const gates = [
      ["H1", "decodes", "decodes of the answer", small.decodes, large.decodes, 1],
      ["H1", "compares", "edit comparisons unread", small.compares, large.compares, 0],
      ["H8", "names", "characters building names", small.names, large.names, Infinity],
      ["H1", "bytes", "bytes of edits, two rows changed", small.bytes, large.bytes, Infinity],
      ["H7", "reads", "file metadata reads", small.reads, large.reads, 1],
    ] as const;
    const lines = gates.map(([item, name, unit, at, atM, most]) => {
      const pass = at <= most && atM <= most && atM <= 2 * Math.max(at, 1);
      return `gate ${JSON.stringify({ item, gate: `publish ${name} (TS)`, unit, n, m: 10 * n, at, atM, bound: Number.isFinite(most) ? `<= ${most}` : "<= 2x", pass })}`;
    });
    return { lines, flat: lines.every((line) => line.includes('"pass":true')) };
  }

  private static file(id: string): FileMetadata {
    return { storageId: id, sha256: id, size: 1, createdTime: 0, updatedTime: 0 };
  }

  private static answer(rows: number, changed: readonly number[]): unknown {
    return Array.from({ length: rows }, (_, index) => ({
      _id: `row${index}`,
      title: changed.includes(index) ? "changed" : `title ${index}`,
      body: `body ${index}`,
      file: `http://localhost/__convex_embedded/file/f${index}`,
    }));
  }
}
