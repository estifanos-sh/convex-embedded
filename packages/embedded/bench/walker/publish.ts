/**
 * The publish gates ({@link Cost}): one watched answer of `n` rows, each naming a file,
 * is published and then published again with two rows changed, through the runtime's `Watch` over a
 * counting store. Each gate counts what the second publish spends at `n` and `10n`: the decodes
 * of what its edits put, which stay one; the bytes the core's edits carry, which stay with the two changed
 * rows; the characters spent building field names, which stay with the distinct
 * names; and the reads of file metadata, which stay one. Each is one `gate` line, as `run.ts --race scale` reads it.
 */
import { makeFunctionReference } from "convex/server";

import { Core } from "../../src/client/core";
import { Functions } from "../../src/client/described";
import { EmbeddedInvariantError } from "../../src/lib/error";
import type { StorePort } from "../../src/storage/port";
import { ScriptDecoder } from "../../src/storage/decoder";
import { Answers } from "../../src/client/answers";
import type { RunOptions } from "../../src/client/runner";
import { Watch } from "../../src/client/watch";
import { PatchCost } from "./patched";
import { Reader } from "../../src/lib/reader";
import { Transition } from "../../src/lib/transition";
import { Writer } from "../../src/lib/writer";
import type { CallRequest, CoreAnswer, WatchEdit } from "../../src/storage/call";
import type { BlobUrlSurface, FileMetadata, WatchHandler } from "../../src/storage/types";
import type { Cost } from "../../../../docs/spec/sync/pages.yaml";

interface Counts {
  decodes: number;
  names: number;
  reads: number;
  bytes: number;
}

const unused = (): never => {
  throw new EmbeddedInvariantError("the publish gate's store serves only watches and files");
};

export class PublishCost {
  static async run(rows: number): Promise<Counts> {
    const counts: Counts = { decodes: 0, names: 0, reads: 0, bytes: 0 };
    let handler: WatchHandler | undefined;
    const store = PublishCost.store(
      counts,
      {
        open: (opened: WatchHandler) => {
          handler = opened;
          return 1;
        },
        close: () => undefined,
        unheld: () => undefined,
        shown: () => undefined,
        leased: () => () => undefined,
        commit: () => Promise.resolve(0),
      },
      {
        write: (file: FileMetadata) => Promise.resolve(`blob:${file.storageId}`),
        delete: () => undefined,
      },
    );
    const watch = PublishCost.watch(store);
    watch.open(makeFunctionReference<"query">("watch:window"), {}, () => undefined);
    const publish = async (value: unknown, edits?: WatchEdit[]): Promise<void> => {
      await handler?.publish({
        answer: edits === undefined ? PublishCost.encoded(value) : undefined,
        edits,
        puts: edits === undefined ? undefined : puts,
        recipients: 1,
        patched: false,
        transition: new Transition(),
        owed: undefined,
      });
    };
    const changed = [2, Math.floor(rows * 0.9)];
    const edits = changed.map((row): WatchEdit => ({ kind: "set", path: [String(row), "title"] }));
    const puts = Writer.encode((out) => out.value(changed.map(() => "changed")), 32);
    await publish(PublishCost.answer(rows, []));
    const value: Reader["value"] = Reflect.get(Reader.prototype, "value");
    const from = String.fromCharCode;
    Reader.prototype.value = function (this: Reader) {
      counts.decodes += 1;
      return value.call(this);
    };
    String.fromCharCode = (...codes: number[]) => {
      counts.names += codes.length;
      return from(...codes);
    };
    counts.reads = 0;
    try {
      await publish(PublishCost.answer(rows, changed), edits);
    } finally {
      Reader.prototype.value = value;
      String.fromCharCode = from;
    }
    counts.bytes =
      puts.byteLength + edits.reduce((sum, edit) => sum + edit.path.join("").length, 0);
    return counts;
  }

  /**
   * Elements the worker's `Watch` moves landing a one-field change for a subscriber that reads
   * only the edits, as the worker's leader does: the answer of `rows` rows is published whole,
   * then two rows changed, then two others, counting the last; and the elements of the answer it
   * still keeps once that subscriber was handed it, its replica.
   */
  static copied(rows: number): { moved: number; kept: number } {
    let handler: WatchHandler | undefined;
    const store = PublishCost.store(
      { decodes: 0, names: 0, reads: 0, bytes: 0 },
      {
        open: (opened: WatchHandler) => {
          handler = opened;
          return 1;
        },
        close: () => undefined,
        unheld: () => undefined,
        shown: () => undefined,
        leased: () => () => undefined,
        commit: () => Promise.resolve(0),
      },
      { write: () => Promise.resolve(undefined), delete: () => undefined },
    );
    const options: RunOptions = { patched: true };
    PublishCost.watch(store).open(
      makeFunctionReference<"query">("watch:window"),
      {},
      () => undefined,
      undefined,
      options,
    );
    const value = Array.from({ length: rows }, (_, index) => ({ _id: `row${index}`, title: "t" }));
    const publish = (changed?: readonly number[]): void => {
      void handler?.publish({
        answer: changed === undefined ? PublishCost.encoded(value) : undefined,
        edits: changed?.map((row): WatchEdit => ({ kind: "set", path: [String(row), "title"] })),
        puts:
          changed === undefined
            ? undefined
            : Writer.encode((out) => out.value(changed.map(() => "changed")), 32),
        recipients: 1,
        patched: true,
        transition: new Transition(),
        owed: undefined,
      });
    };
    publish();
    publish([2, Math.floor(rows * 0.9)]);
    const moved = PatchCost.moved(() => publish([3, Math.floor(rows * 0.8)]));
    const held: unknown = Reflect.get(Object(handler), "last");
    const seen = new Set<object>();
    const count = (value: unknown): number => {
      if (typeof value !== "object" || value === null || seen.has(value)) return 0;
      seen.add(value);
      return Object.values(value).reduce((sum: number, item) => sum + 1 + count(item), 0);
    };
    const kept = (field: string): unknown =>
      Reflect.get(Object(Reflect.get(Object(held), field)), "value");
    return { moved, kept: count(kept("shown")) + count(kept("held")) };
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = 1_000;
    const small = await PublishCost.run(n);
    const large = await PublishCost.run(10 * n);
    const gates = [
      ["H1", "decodes", "decodes of what the edits put", small.decodes, large.decodes, 1],
      ["H8", "names", "characters building names", small.names, large.names, Infinity],
      ["H1", "bytes", "bytes of edits, two rows changed", small.bytes, large.bytes, Infinity],
      ["H7", "reads", "file metadata reads", small.reads, large.reads, 1],
    ] as const;
    const lines = gates.map(([item, name, unit, at, atM, most]) => {
      const pass = at <= most && atM <= most && atM <= 2 * Math.max(at, 1);
      return `gate ${JSON.stringify({ item, gate: `publish ${name} (TS)`, unit, n, m: 10 * n, at, atM, ratio: atM / Math.max(at, 1), bound: Number.isFinite(most) ? `<= ${most}` : "<= 2x", pass })}`;
    });
    const copied = PublishCost.copied(n);
    const copiedM = PublishCost.copied(10 * n);
    lines.push(
      `gate ${JSON.stringify({ item: "S4", gate: "publish worker copy (TS)", unit: "elements the worker moves landing a one-field change", n, m: 10 * n, at: copied.moved, atM: copiedM.moved, ratio: copiedM.moved / Math.max(copied.moved, 1), bound: "<= 2x", pass: copiedM.moved <= 2 * Math.max(copied.moved, 1) })}`,
      `gate ${JSON.stringify({ item: "B6", gate: "publish worker replica (TS)", unit: "elements of the answer the worker keeps once handed", n, m: 10 * n, at: copied.kept, atM: copiedM.kept, bound: "= 0", pass: copied.kept === 0 && copiedM.kept === 0 })}`,
    );
    const chained = PatchCost.chained(n);
    const chainedM = PatchCost.chained(10 * n);
    lines.push(
      `gate ${JSON.stringify({ item: "S4", gate: "publish chained (TS)", unit: "random patch chains landed in place other than from scratch", n, m: 10 * n, at: chained, atM: chainedM, bound: "= 0", pass: chained === 0 && chainedM === 0 })}`,
    );
    const spliced = PatchCost.splices(n);
    const splicedM = PatchCost.splices(10 * n);
    lines.push(
      `gate ${JSON.stringify({ item: "S1", gate: "publish splices (TS)", unit: "elements moved landing rows / 100 splices", n, m: 10 * n, at: spliced.moved, atM: splicedM.moved, ratio: splicedM.moved / spliced.moved, bound: `<= 2 (rows + put): ${spliced.bound}, ${splicedM.bound}`, pass: spliced.moved <= spliced.bound && splicedM.moved <= splicedM.bound })}`,
    );
    const keys = 100;
    const [keyed, keyedM] = [PatchCost.keyed(keys), PatchCost.keyed(10 * keys)];
    lines.push(
      `gate ${JSON.stringify({ item: "S1", gate: "publish keys (TS)", unit: "entries touched landing new keys on one object", n: keys, m: 10 * keys, at: keyed, atM: keyedM, bound: "<= 20x", pass: keyedM <= 20 * Math.max(keyed, 1) })}`,
    );
    const differ = PatchCost.landed(n);
    const differM = PatchCost.landed(10 * n);
    lines.push(
      `gate ${JSON.stringify({ item: "S1", gate: "publish landed (TS)", unit: "random edit sets landing other than from scratch", n, m: 10 * n, at: differ, atM: differM, bound: "= 0", pass: differ === 0 && differM === 0 })}`,
    );
    return { lines, flat: lines.every((line) => line.includes('"pass":true')) };
  }

  private static watch(store: StorePort): Watch {
    const core = new Core(store, () => Promise.resolve({ hash: "", tables: [] }), {
      functions: new Functions([]),
    });
    return new Watch(core, new Answers(core), (): CallRequest => ({
      kind: "query",
      name: "q",
      args: new Uint8Array(),
      stand: { kind: "any" },
    }));
  }

  private static encoded(value: unknown): CoreAnswer {
    return { kind: "returned", value: Writer.encode((out) => out.value(value), 1024) };
  }

  private static store(counts: Counts, watch: StorePort["watch"], url: BlobUrlSurface): StorePort {
    return {
      clear: unused,
      flush: unused,
      close: unused,
      get identity(): never {
        return unused();
      },
      get doc(): never {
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
      get session(): never {
        return unused();
      },
      get functions(): never {
        return unused();
      },
      get scope(): never {
        return unused();
      },
      watch,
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
        url,
      },
      decoder: new ScriptDecoder(),
    };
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
