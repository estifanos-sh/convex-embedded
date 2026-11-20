/**
 * The publish gates ({@link Cost}): one watched answer of `n` rows, each naming a file,
 * is published and then published again with two rows changed, through the runtime's `Watch` over a
 * counting store. Each gate counts what the second publish spends at `n` and `10n`: the decodes
 * of what its edits put, which stay one; the bytes the core's edits carry, which stay with the two changed
 * rows; the characters spent building field names, which stay with the distinct
 * names; and the reads of file metadata, which stay one. Each is one `gate` line, as `run.ts --race scale` reads it.
 *
 * The lease gates (`W4`) race two subscribers of one answer naming `n` files through the store's
 * `Host`: the first's callback closes it before the second is handed the answer, which must name
 * no URL already given up; and both close while the answer's URLs are minted, which must leave no
 * URL held.
 */
import { tmpdir } from "node:os";

import { makeFunctionReference } from "convex/server";

import { Core } from "../../src/client/core";
import { Functions } from "../../src/client/described";
import { EmbeddedInvariantError } from "../../src/lib/error";
import type { StoreBinding } from "../../src/storage/binding";
import { FileSlot } from "../../src/node/slot";
import { Host } from "../../src/storage/host";
import { Answers } from "../../src/client/answers";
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
        transition: new Transition(),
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
   * Two subscribers of one answer naming `rows` files, delivered through the store's `Host`:
   * `revoked` counts the URLs the second is handed after the first's callback closed the first,
   * each one already given up; `kept` the URLs still held once two more closed while the answer's
   * URLs were minted.
   */
  static async race(rows: number): Promise<{ revoked: number; kept: number }> {
    const host = new Host(new FileSlot(tmpdir()));
    const live = new Set<string>();
    const store = PublishCost.store(
      { decodes: 0, names: 0, reads: 0, bytes: 0 },
      {
        open: (opened: WatchHandler) => host.watching(opened),
        close: (id: number) => host.unwatch(id),
        unheld: () => undefined,
        commit: () => Promise.resolve(0),
      },
      {
        write: (file: FileMetadata) => {
          live.add(`blob:${file.storageId}`);
          return Promise.resolve(`blob:${file.storageId}`);
        },
        delete: (url: string) => {
          live.delete(url);
        },
      },
    );
    const watch = PublishCost.watch(store);
    const query = makeFunctionReference<"query">("watch:window");
    const released = {
      answer: PublishCost.encoded(PublishCost.answer(rows, [])),
      edits: undefined,
      puts: undefined,
      transition: new Transition(),
    };
    let revoked = 0;
    const first = watch.open(query, {}, () => first());
    const second = watch.open(query, {}, (value) => {
      if (!Array.isArray(value)) return;
      for (const row of value) {
        const url: unknown = Reflect.get(Object(row), "file");
        if (typeof url === "string" && !live.has(url)) revoked += 1;
      }
    });
    await host.publish([1, 2], released);
    second();
    const third = watch.open(query, {}, () => undefined);
    const fourth = watch.open(query, {}, () => undefined);
    const minting = host.publish([3, 4], { ...released });
    third();
    fourth();
    await minting;
    return { revoked, kept: live.size };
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
      return `gate ${JSON.stringify({ item, gate: `publish ${name} (TS)`, unit, n, m: 10 * n, at, atM, bound: Number.isFinite(most) ? `<= ${most}` : "<= 2x", pass })}`;
    });
    const raced = await PublishCost.race(n);
    const racedM = await PublishCost.race(10 * n);
    for (const [name, unit, at, atM] of [
      ["revoked URLs", "given-up URLs a later recipient is handed", raced.revoked, racedM.revoked],
      ["kept URLs", "URLs held after every recipient closed mid-mint", raced.kept, racedM.kept],
    ] as const) {
      const pass = at === 0 && atM === 0;
      lines.push(
        `gate ${JSON.stringify({ item: "W4", gate: `publish ${name} (TS)`, unit, n, m: 10 * n, at, atM, bound: "= 0", pass })}`,
      );
    }
    const spliced = PatchCost.splices(n);
    const splicedM = PatchCost.splices(10 * n);
    lines.push(
      `gate ${JSON.stringify({ item: "S1", gate: "publish splices (TS)", unit: "elements moved landing rows / 100 splices", n, m: 10 * n, at: spliced.moved, atM: splicedM.moved, ratio: splicedM.moved / spliced.moved, bound: `<= 2 (rows + put): ${spliced.bound}, ${splicedM.bound}`, pass: spliced.moved <= spliced.bound && splicedM.moved <= splicedM.bound })}`,
    );
    const differ = PatchCost.landed(n);
    const differM = PatchCost.landed(10 * n);
    lines.push(
      `gate ${JSON.stringify({ item: "S1", gate: "publish landed (TS)", unit: "random edit sets landing other than from scratch", n, m: 10 * n, at: differ, atM: differM, bound: "= 0", pass: differ === 0 && differM === 0 })}`,
    );
    return { lines, flat: lines.every((line) => line.includes('"pass":true')) };
  }

  private static watch(store: StoreBinding): Watch {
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

  private static store(
    counts: Counts,
    watch: StoreBinding["watch"],
    url: BlobUrlSurface,
  ): StoreBinding {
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
