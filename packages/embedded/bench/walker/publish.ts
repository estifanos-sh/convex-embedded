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
import { ScriptDecoder } from "../../src/storage/decoder";
import { FileSlot } from "../../src/node/slot";
import { Host } from "../../src/storage/host";
import { Answers } from "../../src/client/answers";
import { Objects } from "../../src/client/objects";
import type { RunOptions } from "../../src/client/runner";
import { Watch } from "../../src/client/watch";
import { Patch } from "../../src/client/patch";
import { PatchCost } from "./patched";
import { Reader } from "../../src/lib/reader";
import { Transition } from "../../src/lib/transition";
import { Writer } from "../../src/lib/writer";
import type { CallRequest, CoreAnswer, WatchEdit } from "../../src/storage/call";
import type { BlobUrlSurface, FileMetadata, WatchHandler } from "../../src/storage/types";
import type { Cost } from "../../../../docs/spec/sync/pages.yaml";
import type { Urls } from "../../../../docs/spec/queries/watches.yaml";

interface Counts {
  decodes: number;
  names: number;
  reads: number;
  bytes: number;
  holds: number;
  releases: number;
}

const FILE = "http://localhost/__convex_embedded/file/";

const unused = (): never => {
  throw new EmbeddedInvariantError("the publish gate's store serves only watches and files");
};

export class PublishCost {
  static async run(rows: number): Promise<Counts> {
    const counts: Counts = { decodes: 0, names: 0, reads: 0, bytes: 0, holds: 0, releases: 0 };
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
        dropped: edits === undefined ? undefined : [],
        edits,
        puts: edits === undefined ? undefined : puts,
        recipients: 1,
        patched: false,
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
    const { hold, release } = Objects.prototype;
    Objects.prototype.hold = function (this: Objects, locals: Iterable<string>) {
      const held = [...locals];
      counts.holds += held.length;
      hold.call(this, held);
    };
    Objects.prototype.release = function (this: Objects, locals: Iterable<string>) {
      const released = [...locals];
      counts.releases += released.length;
      release.call(this, released);
    };
    counts.reads = 0;
    try {
      await publish(PublishCost.answer(rows, changed), edits);
    } finally {
      Reader.prototype.value = value;
      String.fromCharCode = from;
      Object.assign(Objects.prototype, { hold, release });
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
    const host = new Host("Bench", new FileSlot(tmpdir()));
    const live = new Set<string>();
    const store = PublishCost.store(
      { decodes: 0, names: 0, reads: 0, bytes: 0, holds: 0, releases: 0 },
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
      dropped: undefined,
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

  /**
   * Elements the worker's `Watch` moves landing a one-field change for a subscriber that reads
   * only the edits, as the worker's leader does: the answer of `rows` rows is published whole,
   * then two rows changed, then two others, counting the last; and the elements of the answer it
   * still keeps once that subscriber was handed it, its replica.
   */
  static copied(rows: number): { moved: number; kept: number } {
    let handler: WatchHandler | undefined;
    const store = PublishCost.store(
      { decodes: 0, names: 0, reads: 0, bytes: 0, holds: 0, releases: 0 },
      {
        open: (opened: WatchHandler) => {
          handler = opened;
          return 1;
        },
        close: () => undefined,
        unheld: () => undefined,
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
        dropped: changed === undefined ? undefined : [],
        edits: changed?.map((row): WatchEdit => ({ kind: "set", path: [String(row), "title"] })),
        puts:
          changed === undefined
            ? undefined
            : Writer.encode((out) => out.value(changed.map(() => "changed")), 32),
        recipients: 1,
        patched: true,
        transition: new Transition(),
      });
    };
    publish();
    publish([2, Math.floor(rows * 0.9)]);
    const moved = PatchCost.moved(() => publish([3, Math.floor(rows * 0.8)]));
    const held: unknown = Reflect.get(Object(handler), "held");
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

  /**
   * Cases of random subscribers of one watch, opening, closing, joining with the answer whole and
   * handed edits that name, drop and move files, after any step of which the URLs held differ from
   * those the open subscribers' answers name, or one of those was given up ({@link Urls}).
   */
  static async urls(cases: number): Promise<number> {
    let seed = 4_241;
    const draw = (below: number): number =>
      ((seed = (Math.imul(seed, 1_103_515_245) + 12_345) >>> 0) >>> 8) % below;
    let differ = 0;
    for (let at = 0; at < cases; at++) if (!(await PublishCost.lifetime(draw))) differ += 1;
    return differ;
  }

  private static async lifetime(draw: (below: number) => number): Promise<boolean> {
    const live = new Set<string>();
    const handlers = new Map<number, WatchHandler>();
    const unheld = new Set<number>();
    let ids = 0;
    const store = PublishCost.store(
      { decodes: 0, names: 0, reads: 0, bytes: 0, holds: 0, releases: 0 },
      {
        open: (opened: WatchHandler) => {
          ids += 1;
          handlers.set(ids, opened);
          return ids;
        },
        close: (id: number) => {
          handlers.delete(id);
          unheld.delete(id);
        },
        unheld: (id: number) => {
          unheld.add(id);
        },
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
    const shown = new Map<number, unknown>();
    const patched = new Set<number>();
    const wholes: Array<{ value: unknown; text: string }> = [];
    const stops = new Map<number, () => void>();
    const file = (): string | null => (draw(3) === 0 ? null : `${FILE}f${draw(6)}`);
    const row = (): Record<string, unknown> => ({
      _id: `r${draw(1_000)}`,
      file: file(),
      title: "t",
    });
    let answer: Array<Record<string, unknown>> = Array.from({ length: draw(6) }, row);
    const open = (): number => {
      let id = 0;
      const reads = draw(2) === 0;
      const options: RunOptions = { patched: reads };
      const stop = watch.open(
        query,
        {},
        (value, info) => {
          if (reads && info?.patch !== undefined)
            shown.set(id, Patch.apply(shown.get(id), info.patch));
          else {
            shown.set(id, reads ? structuredClone(value) : value);
            wholes.push({ value, text: JSON.stringify(value) });
          }
        },
        undefined,
        options,
      );
      id = ids;
      if (reads) patched.add(id);
      stops.set(id, stop);
      return id;
    };
    const filed = (value: unknown): string[] =>
      typeof value === "string" && value.startsWith(FILE)
        ? [value.slice(FILE.length)]
        : Array.isArray(value)
          ? value.flatMap(filed)
          : typeof value === "object" && value !== null
            ? Object.values(value).flatMap(filed)
            : [];
    const publish = async (
      to: readonly number[],
      edits?: WatchEdit[],
      puts?: unknown[],
      dropped?: string[],
    ) => {
      const released = {
        answer: edits === undefined ? PublishCost.encoded(answer) : undefined,
        dropped,
        edits,
        puts: puts === undefined ? undefined : Writer.encode((out) => out.value(puts), 32),
        recipients: to.length,
        patched: to.every((id) => patched.has(id)),
        transition: new Transition(),
      };
      await Promise.all(to.map(async (id) => handlers.get(id)?.publish(released)));
    };
    const held = (): boolean => {
      const named = new Set<string>();
      for (const value of shown.values())
        if (Array.isArray(value))
          for (const item of value) {
            const url: unknown = Reflect.get(Object(item), "file");
            if (typeof url === "string") named.add(url);
          }
      const text = JSON.stringify(answer).replaceAll(FILE, "blob:");
      return (
        named.size === live.size &&
        [...named].every((url) => live.has(url)) &&
        [...shown.values()].every((value) => JSON.stringify(value) === text) &&
        wholes.every(({ value, text: handed }) => JSON.stringify(value) === handed)
      );
    };
    const patch = (to: readonly number[]): Promise<void> => {
      const edits: WatchEdit[] = [];
      const puts: unknown[] = [];
      const dropped: string[] = [];
      if (answer.length > 0 && draw(2) === 0)
        for (let at = draw(answer.length); at < answer.length; at += 1 + draw(3)) {
          const key = draw(2) === 0 ? "file" : "title";
          const put = key === "file" ? file() : `t${draw(1_000)}`;
          edits.push({ kind: "set", path: [String(at), key] });
          puts.push(put);
          dropped.push(...filed(answer[at]?.[key]));
          answer = answer.map((item, index) => (index === at ? { ...item, [key]: put } : item));
        }
      else {
        const at = draw(answer.length + 1);
        const cut = draw(answer.length - at + 1);
        const insert = Array.from({ length: draw(3) }, row);
        edits.push({ kind: "splice", path: [], at, cut, put: insert.length });
        puts.push(...insert);
        dropped.push(...filed(answer.slice(at, at + cut)));
        answer = [...answer.slice(0, at), ...insert, ...answer.slice(at + cut)];
      }
      return publish(to, edits, puts, dropped);
    };
    const first = Array.from({ length: 1 + draw(3) }, open);
    await publish(first);
    let kept = held();
    for (let step = 0; step < 12 && kept; step++) {
      const subscribers = [...stops.keys()];
      const pick = draw(6);
      if (pick === 0 && subscribers.length > 0) {
        const id = subscribers[draw(subscribers.length)] ?? 0;
        stops.get(id)?.();
        stops.delete(id);
        shown.delete(id);
      } else if (pick === 1) await publish([open()]);
      else if (subscribers.length > 0) {
        await Promise.all(Array.from({ length: 1 + draw(3) }, () => patch(subscribers)));
      }
      const whole = [...unheld];
      unheld.clear();
      if (whole.length > 0) await publish(whole);
      kept = held();
    }
    for (const stop of stops.values()) stop();
    return kept && live.size === 0;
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
      ["S2", "holds", "URL holds, no file changed", small.holds, large.holds, Infinity],
      ["S2", "releases", "URL releases, no file changed", small.releases, large.releases, Infinity],
    ] as const;
    const lines = gates.map(([item, name, unit, at, atM, most]) => {
      const pass = at <= most && atM <= most && atM <= 2 * Math.max(at, 1);
      return `gate ${JSON.stringify({ item, gate: `publish ${name} (TS)`, unit, n, m: 10 * n, at, atM, ratio: atM / Math.max(at, 1), bound: Number.isFinite(most) ? `<= ${most}` : "<= 2x", pass })}`;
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
    const lived = await PublishCost.urls(n / 10);
    const livedM = await PublishCost.urls(n);
    lines.push(
      `gate ${JSON.stringify({ item: "S2", gate: "publish URLs (TS)", unit: "random subscriber histories holding other URLs than their answers name, or answering or keeping other values", n: n / 10, m: n, at: lived, atM: livedM, bound: "= 0", pass: lived === 0 && livedM === 0 })}`,
    );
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
