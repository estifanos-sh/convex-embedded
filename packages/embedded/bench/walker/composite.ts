import { ConvexError, convexToJson, jsonToConvex, type Value } from "convex/values";

import type { Kind } from "../../src/sequence/schema";
import { Diff } from "../../src/sequence/diff";
import {
  decodeEntry,
  decodeResolved,
  type Record as Pushed,
  resolvedBytes,
} from "../../src/sequence/op";
import { Field } from "../../src/sequence/v2/field";
import { FOLD } from "../../src/sequence/v2/integrate";
import { Mint } from "../../src/sequence/v2/mint";
import { Id as Ident, Writer } from "../../src/sequence/id";
import { Edit, type EditForm, MarkEdit } from "../../src/sequence/v2/ops";
import type { Range } from "../../src/sequence/v2/resolve";
import { Tag } from "../../src/sequence/v2/tag";
import { Hashes } from "../../src/sequence/v2/view";
import { Values } from "../../src/sequence/values";
import { pointerPart } from "../../src/schema/id";
import type { Id, MutationCtx } from "../../src/component/server";
import type { Audited } from "../../../../docs/spec/sync/drift.yaml";
import type { Chained, Sealed, Window as WindowLaw } from "../../../../docs/spec/fields/base.yaml";
import type { Shared } from "../../../../docs/spec/fields/lineage.yaml";
import { DocumentSize } from "../../src/lib/size";
import { Audit } from "../../src/component/sequenced/audit";
import { Ancestry } from "../../src/component/sequenced/ancestry";
import { Base, type Unsealed } from "../../src/component/sequenced/base";
import type { Folded } from "../../src/component/sequenced/branch";
import { Bytes } from "../../src/component/sequenced/bytes";
import { Compile } from "../../src/component/sequenced/compile";
import type { Window } from "../../src/component/sequenced/windowed";
import { Windows } from "../../src/component/sequenced/windows";
import { Composite } from "../../src/component/sequenced/composite";
import { Floors } from "../../src/component/sequenced/floors";
import { Folds } from "../../src/component/sequenced/folds";
import { Kinds } from "../../src/component/sequenced/kinds";
import { Links } from "../../src/component/sequenced/links";
import { Rope } from "../../src/component/sequenced/rope";
import { Sweeps } from "../../src/component/sequenced/sweeps";
import { Writes } from "../../src/component/sequenced/writes";
import { Meter } from "../../src/component/meter";
import { Apps } from "./apps";
import { Deployment, type Spent } from "./deployment";
import { named } from "./kinds";

/** What a Head's compile read, by the three ways `Kinds3.headReads` runs it. */
export interface HeadReads {
  readonly pages: { readonly of: number; readonly once: number; readonly twice: number };
  readonly documents: { readonly of: number; readonly once: number; readonly twice: number };
  readonly mismatches: number;
}

/** A device's record of the field, as it authored it on its overlay. */
interface Rec {
  readonly counter: number;
  readonly base: number;
  readonly since: number;
  readonly pin: number;
  readonly clock: number;
  readonly edits: readonly Edit[];
  readonly written: Value;
  readonly params: readonly [number, number, number, number];
}

/** A record as its run hands it `enqueue`: its sealed `B` and its write's cut. */
interface Enqueued {
  readonly rec: Rec;
  readonly base: Unsealed;
  readonly written: Value;
  readonly windows: readonly Window[];
}

const FIELD = "kinds|k1|value";
const SECRET = new Uint8Array(32).fill(7);

/** A device holding a field of any kind but text on the v2 `Field`, as the store holds it. */
class Device {
  readonly field: Field;
  known = 0;
  next = 0;
  clock = 0;
  readonly inflight: Rec[] = [];
  /** Its replica's root, which every writer a reclaim gives it keeps. */
  readonly root: string;
  reclaims = 0;

  constructor(
    kind: Kind,
    public writer: Writer,
  ) {
    this.field = new Field(kind);
    this.root = writer.hex;
  }

  /** The pin it would send: the lowest floor of its records in flight, or the seq it holds. */
  get pin(): number {
    let pin = this.known;
    for (const rec of this.inflight) pin = Math.min(pin, rec.pin);
    return pin;
  }

  /**
   * Canonical with every record in flight folded as its own; one whose ids the canonical no longer
   * holds (it stood on a record the deployment Head'ed or refused) is doomed, and folds nothing.
   */
  overlay(): Field {
    const overlay = this.field.clone();
    this.inflight.forEach((rec, at) => {
      const trial = overlay.clone();
      try {
        trial.place(
          rec.edits,
          {
            writer: this.writer,
            base: rec.base,
            pin: rec.pin,
            seq: FOLD + at,
            own: true,
            names: false,
          },
          new Mint(this.writer, rec.clock),
        );
      } catch {
        return;
      }
      overlay.place(
        rec.edits,
        {
          writer: this.writer,
          base: rec.base,
          pin: rec.pin,
          seq: FOLD + at,
          own: true,
          names: false,
        },
        new Mint(this.writer, rec.clock),
      );
    });
    return overlay;
  }
}

/**
 * The component's text-free path over an in-memory deployment: devices on the v2 `Field` author
 * records by the write law, push them through `Base` and `Compile`, and the sequencer places them
 * with `Composite`; each device learns the log as a feed delivers it, its own entries placed as its
 * own and every other applied. Every device must end on the head's value and root.
 */
/** {@link Shared}, {@link Sealed} */
export interface Handed {
  readonly hosted: number;
  readonly bytes: number;
  readonly frame: number;
  readonly json: number;
}

const hosting = (field: string, value: Value): { path: string; id: string }[] => {
  const out: { path: string; id: string }[] = [];
  const visit = (held: Value | undefined, path: string): void => {
    if (typeof held === "string" && held.startsWith("id:"))
      out.push({ path, id: `hosted:${held.slice(3)}` });
    else if (Array.isArray(held)) held.forEach((item, at) => visit(item, `${path}/${at}`));
    else
      for (const [key, item] of Object.entries(Values.object(held ?? null) ?? {}))
        visit(item, `${path}/${pointerPart(key)}`);
  };
  visit(value, `/${pointerPart(field)}`);
  return out;
};

const hosted = (value: Value | undefined): Value | undefined => {
  if (typeof value === "string" && value.startsWith("id:")) return `hosted:${value.slice(3)}`;
  if (Array.isArray(value)) return value.map((item) => hosted(item) ?? null);
  const fields = Values.object(value ?? null);
  return fields === undefined
    ? value
    : Object.fromEntries(Object.entries(fields).map(([key, item]) => [key, hosted(item) ?? null]));
};

export class Kinds3 {
  readonly deployment = new Deployment();
  readonly devices: Device[];
  readonly outcomes = { merge: 0, head: 0, none: 0, rejected: 0 };
  /** Every `diverge`-th record's run writes otherwise than its device did (a Head); 0 for none. */
  diverge = 0;
  /** Every `reclaim`-th push of a device, it then takes a fresh writer under its root; 0 for none. */
  reclaim = 0;
  reclaimed = 0;
  /** {@link WindowLaw} */
  crossed = 0;
  check = false;
  unequal = 0;
  tamper: ((base: Value) => Value) | undefined;

  constructor(
    readonly name: string,
    readonly kind: Kind,
    writers: number,
  ) {
    this.devices = Array.from(
      { length: writers },
      (_, at) => new Device(kind, Writer.replica(`k${at}`)),
    );
  }

  async start(): Promise<void> {
    await this.deployment.run("start", (ctx: MutationCtx) =>
      new Writes(ctx.db).start(FIELD, this.kind, { table: "kinds", rowId: "k1", field: "value" }),
    );
    await this.pins();
  }

  /** Device `w` authors `params`' mutation as a record, held until pushed. */
  author(w: number, params: readonly [number, number, number, number]): void {
    this.write(w, (value) => Apps.mutate(this.name, value, params), params);
  }

  /** Device `w` authors `mutate`'s write of the value it shows as a record, held until pushed. */
  write(
    w: number,
    mutate: (value: Value) => Value,
    params: readonly [number, number, number, number] = [0, 0, 0, 0],
  ): void {
    const device = this.devices[w] as Device;
    const overlay = device.overlay();
    const written = mutate(overlay.value());
    const changes = Diff.edits(overlay, written, device.writer, device.clock);
    const mint = new Mint(device.writer, device.clock);
    const edits = overlay.resolve(
      changes,
      {
        writer: device.writer,
        base: device.known,
        pin: device.pin,
        seq: FOLD + device.inflight.length,
        own: true,
        names: false,
      },
      mint,
    );
    if (edits.length === 0) return;
    device.inflight.push({
      counter: device.next,
      base: device.known,
      since: device.inflight[0]?.counter ?? device.next,
      pin: device.pin,
      clock: device.clock,
      edits,
      written,
      params,
    });
    device.next += 1;
    device.clock = mint.clock;
  }

  /** Device `w` pushes the records it holds from `from` up to `to`, one call. */
  async push(w: number, from: number, to?: number): Promise<Spent> {
    const device = this.devices[w] as Device;
    const { spent } = await this.deployment.run("push", async (ctx: MutationCtx) => {
      const base = new Base(ctx.db, SECRET);
      for (const rec of device.inflight.slice(from, to)) await this.#push(ctx, base, device, rec);
    });
    return spent;
  }

  /**
   * The head outcome's compile of device `w`'s record `from`, counted three ways over the same `B`:
   * `Compile.of` on a record that carries no edits (a Head), the first compile alone (what a merge
   * reads), and the first compile and then the Head's as two separate compiles (what the deployment
   * did before they shared their pages). `mismatches` counts the outputs of `of` that differ from
   * the separate compiles' bytes: the Head's edits, and the merge of a record carrying the first
   * compile's own edits.
   */
  async headReads(w: number, from: number): Promise<HeadReads> {
    const device = this.devices[w] as Device;
    const rec = device.inflight[from] as Rec;
    const record = (edits: readonly Edit[]): Pushed => ({
      counter: rec.counter,
      clock: rec.clock,
      since: rec.since,
      fields: [
        {
          field: new TextEncoder().encode(FIELD),
          base: rec.base,
          edits: { kind: "resolved", edits },
        },
      ],
    });
    const measure = async (
      work: (ctx: MutationCtx, read: Awaited<ReturnType<Base["read"]>>) => Promise<void>,
    ): Promise<Spent> =>
      (
        await this.deployment.run("headReads", async (ctx: MutationCtx) => {
          await Ancestry.file(ctx.db, device.root, device.writer);
          await work(ctx, await this.#read(new Base(ctx.db, SECRET), device, rec));
        })
      ).spent;
    const pages = (spent: Spent): number =>
      (spent.tables.get("orderPages")?.docs ?? 0) + (spent.tables.get("viewPages")?.docs ?? 0);
    const wrote = (read: Awaited<ReturnType<Base["read"]>>) => ({
      field: FIELD,
      kind: this.kind,
      base: read,
      written: rec.written,
    });
    const head = Writer.head(device.writer, rec.counter);
    let first: Edit[] = [];
    let second: Edit[] = [];
    let of: Awaited<ReturnType<typeof Compile.of>> | undefined;
    let merged: Awaited<ReturnType<typeof Compile.of>> | undefined;
    const base = await measure(async () => {});
    const once = await measure(async (ctx, read) => {
      first = (
        await Compile.field(ctx, wrote(read), device.writer, new Mint(device.writer, rec.clock))
      ).edits;
    });
    const twice = await measure(async (ctx, read) => {
      first = (
        await Compile.field(ctx, wrote(read), device.writer, new Mint(device.writer, rec.clock))
      ).edits;
      second = (await Compile.field(ctx, wrote(read), device.writer, new Mint(head, 0))).edits;
    });
    const single = await measure(async (ctx, read) => {
      of = await Compile.of(ctx, record([]), device.writer, [wrote(read)]);
    });
    await measure(async (ctx, read) => {
      merged = await Compile.of(ctx, record(first), device.writer, [wrote(read)]);
    });
    const mismatches =
      (of?.outcome === "head" &&
      Bytes.equal(of.queued[0]?.changes ?? new Uint8Array(), resolvedBytes(second))
        ? 0
        : 1) +
      (merged?.outcome === "merge" &&
      Bytes.equal(merged.queued[0]?.changes ?? new Uint8Array(), resolvedBytes(first))
        ? 0
        : 1);
    return {
      pages: {
        of: pages(single) - pages(base),
        once: pages(once) - pages(base),
        twice: pages(twice) - pages(base),
      },
      documents: {
        of: single.documentsRead - base.documentsRead,
        once: once.documentsRead - base.documentsRead,
        twice: twice.documentsRead - base.documentsRead,
      },
      mismatches,
    };
  }

  /** What reading the `B` of every record device `w` holds unpushed spends, alone in a call. */
  async base(w: number, from: number): Promise<Spent> {
    const device = this.devices[w] as Device;
    const { spent } = await this.deployment.run("B", async (ctx: MutationCtx) => {
      const base = new Base(ctx.db, SECRET);
      for (const rec of device.inflight.slice(from)) await this.#read(base, device, rec);
    });
    return spent;
  }

  /**
   * The bytes each of device `w`'s records from `from` answers, read ahead as one segment
   * ({@link Chained}): each read folds the records before it as merged, as `sequencer.prepare` does.
   */
  async chain(w: number, from: number): Promise<number[]> {
    const device = this.devices[w] as Device;
    const answered: number[] = [];
    await this.deployment.run("chain", async (ctx: MutationCtx) => {
      const base = new Base(ctx.db, SECRET, true);
      const mates: Folded[] = [];
      for (const rec of device.inflight.slice(from)) {
        const span = { since: rec.since, counter: rec.counter };
        const batch = new Map([[FIELD, mates]]);
        const read = await base.read(FIELD, this.kind, device.writer.bytes, rec.base, batch, span);
        const value = read.chain?.json ?? JSON.stringify(read.chain?.edits ?? read.value ?? null);
        answered.push((read.state?.byteLength ?? 0) + value.length);
        const { counter, base: at, pin, edits, clock } = rec;
        mates.push({ counter, base: at, pin, edits, clock, merged: true });
      }
    });
    return answered;
  }

  async handed(w: number, from: number): Promise<Handed[]> {
    const device = this.devices[w] as Device;
    const out: Handed[] = [];
    let hosted = 0;
    const count = (value: Value | undefined): void => {
      if (typeof value === "string") hosted += 1;
      else if (Array.isArray(value)) for (const item of value) count(item);
      else for (const item of Object.values(Values.object(value ?? null) ?? {})) count(item);
    };
    await this.deployment.run("handed", async (ctx: MutationCtx) => {
      const base = new Base(ctx.db, SECRET, true);
      const links = new Links(async (_table, field, values) => {
        values.forEach(count);
        return values.map((value) => hosting(field, value));
      });
      const mates: Folded[] = [];
      for (const rec of device.inflight.slice(from)) {
        const span = { since: rec.since, counter: rec.counter };
        const batch = new Map([[FIELD, mates]]);
        const read = await base.read(FIELD, this.kind, device.writer.bytes, rec.base, batch, span);
        hosted = 0;
        const [row] = await links.whole([
          {
            table: "kinds",
            rowId: "k1",
            lineage: "k1",
            fields: [
              { field: "value", ref: FIELD, base: base.seal(device.writer.bytes, FIELD, read) },
            ],
          },
        ]);
        const json = row?.fields[0]?.base.json ?? "";
        const frame = row?.fields[0]?.base.state ?? new ArrayBuffer(0);
        out.push({
          hosted,
          bytes: DocumentSize.value(row) - DocumentSize.value(json) - DocumentSize.value(frame),
          frame: frame.byteLength,
          json: json.length,
        });
        const { counter, base: at, pin, edits, clock } = rec;
        mates.push({ counter, base: at, pin, edits, clock, merged: true });
      }
    });
    return out;
  }

  /** The bytes each record of `w` from `to` hands `enqueue`, `from..to` folded ({@link Sealed}). */
  async enqueued(w: number, from: number, to: number): Promise<number[]> {
    return (await this.#enqueues(w, from, to)).map(({ base, written, windows }) =>
      DocumentSize.value({ base, written, windows }),
    );
  }

  /** What each record of `w` from `to`'s compile reads, `from..to` folded, each a call of its own. */
  async compiles(w: number, from: number, to: number): Promise<Spent[]> {
    const device = this.devices[w] as Device;
    const out: Spent[] = [];
    for (const { rec, base, written, windows } of await this.#enqueues(w, from, to)) {
      const record: Pushed = {
        counter: rec.counter,
        clock: rec.clock,
        since: rec.since,
        fields: [
          {
            field: new TextEncoder().encode(FIELD),
            base: rec.base,
            edits: { kind: "resolved", edits: rec.edits },
          },
        ],
      };
      const { spent } = await this.deployment.run("compile", async (ctx: MutationCtx) =>
        Compile.of(ctx, record, device.writer, [
          { field: FIELD, kind: this.kind, base, written, windows },
        ]),
      );
      out.push(spent);
    }
    return out;
  }

  /** Each record of `w` from `to` as its run hands it `enqueue`, `from..to` folded ({@link Sealed}). */
  async #enqueues(w: number, from: number, to: number): Promise<Enqueued[]> {
    const device = this.devices[w] as Device;
    const folded = device.inflight.slice(from, to);
    const last = folded.at(-1);
    const first = folded[0];
    if (last === undefined || first === undefined) throw new Error("no record to fold");
    await this.deployment.run("fold", async (ctx: MutationCtx) =>
      Folds.write(ctx, FIELD, device.writer, first.base, first.since, last.counter),
    );
    const out: Enqueued[] = [];
    await this.deployment.run("enqueued", async (ctx: MutationCtx) => {
      const base = new Base(ctx.db, SECRET, true);
      const links = new Links(async (_table, field, values) =>
        values.map((value) => hosting(field, value)),
      );
      const mates: Folded[] = [];
      for (const rec of device.inflight.slice(to)) {
        const span = { since: rec.since, counter: rec.counter };
        const batch = new Map([[FIELD, mates]]);
        const read = await base.read(FIELD, this.kind, device.writer.bytes, rec.base, batch, span);
        const [row] = await links.whole([
          {
            table: "kinds",
            rowId: "k1",
            lineage: "k1",
            fields: [
              { field: "value", ref: FIELD, base: base.seal(device.writer.bytes, FIELD, read) },
            ],
          },
        ]);
        const rebuilt = row?.fields[0]?.base;
        if (rebuilt?.json === undefined) throw new Error("no JSON");
        const { value: _value, json, ...sealed } = rebuilt;
        const cut = Windows.of(
          this.kind,
          jsonToConvex(JSON.parse(json)),
          hosted(rec.written) ?? null,
        );
        out.push({ rec, base: sealed, written: cut.written, windows: cut.windows });
        const { counter, base: at, pin, edits, clock } = rec;
        mates.push({ counter, base: at, pin, edits, clock, merged: true });
      }
    });
    return out;
  }

  /** The records of `w` from `from`, read ahead as one segment, a link rebuilds wrongly ({@link Chained}). */
  async mismatched(w: number, from: number): Promise<number> {
    const device = this.devices[w] as Device;
    const canonical = (value: Value | undefined): string =>
      JSON.stringify(convexToJson(value ?? null), (_key, held: unknown) =>
        typeof held === "object" && held !== null && !Array.isArray(held)
          ? Object.fromEntries(Object.entries(held).sort(([a], [b]) => (a < b ? -1 : 1)))
          : held,
      );
    let wrong = 0;
    await this.deployment.run("mismatched", async (ctx: MutationCtx) => {
      const chained = new Base(ctx.db, SECRET, true);
      const whole = new Base(ctx.db, SECRET);
      const links = new Links(async (_table, field, values) =>
        values.map((value) => hosting(field, value)),
      );
      const mates: Folded[] = [];
      for (const rec of device.inflight.slice(from)) {
        const span = { since: rec.since, counter: rec.counter };
        const batch = new Map([[FIELD, mates]]);
        const read = (base: Base) =>
          base.read(FIELD, this.kind, device.writer.bytes, rec.base, batch, span);
        const link = chained.seal(device.writer.bytes, FIELD, await read(chained));
        const expected = whole.seal(device.writer.bytes, FIELD, await read(whole));
        try {
          const [row] = await links.whole([
            {
              table: "kinds",
              rowId: "k1",
              lineage: "k1",
              fields: [{ field: "value", ref: FIELD, base: link }],
            },
          ]);
          const rebuilt = row?.fields[0]?.base;
          if (rebuilt === undefined) throw new Error("no field");
          chained.verify(device.writer.bytes, FIELD, rebuilt);
          const value =
            rebuilt.json === undefined ? rebuilt.value : jsonToConvex(JSON.parse(rebuilt.json));
          if (canonical(value) !== canonical(hosted(expected.value))) throw new Error("value");
        } catch {
          wrong += 1;
        }
        const { counter, base: at, pin, edits, clock } = rec;
        mates.push({ counter, base: at, pin, edits, clock, merged: true });
      }
    });
    return wrong;
  }

  async #read(base: Base, device: Device, rec: Rec): ReturnType<Base["read"]> {
    return base.read(FIELD, this.kind, device.writer.bytes, rec.base, new Map(), {
      since: rec.since,
      counter: rec.counter,
    });
  }

  async #push(ctx: MutationCtx, base: Base, device: Device, rec: Rec): Promise<void> {
    await Ancestry.file(ctx.db, device.root, device.writer);
    const read = await this.#read(base, device, rec);
    const record: Pushed = {
      counter: rec.counter,
      clock: rec.clock,
      since: rec.since,
      fields: [
        {
          field: new TextEncoder().encode(FIELD),
          base: rec.base,
          edits: { kind: "resolved", edits: rec.edits },
        },
      ],
    };
    // A divergent run's handler writes its other arguments' mutation of the value its `B` holds.
    let written = rec.written;
    if (this.diverge > 0 && rec.counter % this.diverge === this.diverge - 1) {
      const { reach } = await Composite.open(
        ctx.db,
        FIELD,
        this.kind,
        Bytes.of(read.state ?? new ArrayBuffer(0)),
        true,
      );
      const value = await reach.read((field) => field.value());
      try {
        written = Apps.mutate(this.name, value, Apps.diverge(rec.params));
      } catch {
        // The app's mutation reads a shape `B` may not hold yet: it writes the device's value.
      }
    }
    if (this.tamper !== undefined && read.value !== undefined) written = this.tamper(read.value);
    const cut =
      read.value === undefined
        ? { written, windows: [] }
        : Windows.of(this.kind, read.value, written);
    this.crossed +=
      (read.state?.byteLength ?? 0) +
      JSON.stringify(convexToJson(cut.written)).length +
      JSON.stringify(cut.windows).length;
    const compile = async (write: Value, windows: readonly Window[]) => {
      try {
        return await Compile.of(ctx, record, device.writer, [
          { field: FIELD, kind: this.kind, base: read, written: write, windows },
        ]);
      } catch (error) {
        if (!(error instanceof ConvexError)) throw error;
        return JSON.stringify(error.data);
      }
    };
    const compiled = await compile(cut.written, cut.windows);
    if (this.check) {
      const whole = await compile(written, []);
      const shown = (out: typeof whole): string =>
        typeof out === "string"
          ? out
          : `${out.outcome}:${out.queued.map((write) => [...write.changes].join()).join("|")}`;
      if (shown(whole) !== shown(compiled)) this.unequal += 1;
    }
    if (typeof compiled === "string") {
      this.outcomes.rejected += 1;
      return;
    }
    this.outcomes[compiled.outcome] += 1;
    for (const write of compiled.queued) {
      const id = await ctx.db.insert("records", {
        field: write.field,
        writer: Bytes.buffer(device.writer.bytes),
        hex: device.writer.hex,
        counter: rec.counter,
        base: write.base,
        clock: write.clock,
        merged: compiled.outcome === "merge",
        changes: Bytes.buffer(write.changes),
        ...(write.pin === undefined ? {} : { pin: write.pin }),
      });
      await ctx.db.insert("queue", {
        field: write.field,
        record: id,
        hex: device.writer.hex,
        counter: rec.counter,
        needs: write.needs,
      });
    }
  }

  /** The sequencer places what is queued, collecting as it goes; what each batch and collection spent. */
  async sequence(): Promise<{ readonly batches: Spent[]; readonly collects: Spent[] }> {
    const batches: Spent[] = [];
    const collects: Spent[] = [];
    for (;;) {
      const queued = [...this.deployment.tables.table("queue").docs.values()];
      if (queued.length === 0) return { batches, collects };
      const batch = await this.deployment.run("batch", async (ctx: MutationCtx) => {
        const doc = await ctx.db
          .query("heads")
          .withIndex("by_field", (q) => q.eq("field", FIELD))
          .unique();
        if (doc === null) throw new Error("no head");
        const waiting = [];
        for (const { _id } of queued.slice(0, 32)) {
          const held = await ctx.db.get(_id as Id<"queue">);
          const record = held === null ? null : await ctx.db.get(held.record);
          if (held !== null && record !== null) waiting.push({ record, entry: held._id });
        }
        await Composite.place(ctx, doc, this.kind, waiting, false);
      });
      batches.push(batch.spent);
      this.deployment.jobs.length = 0;
      for (;;) {
        const { result, spent } = await this.deployment.run("collect", async (ctx: MutationCtx) =>
          new Sweeps(ctx).collect(FIELD, await new Floors(ctx.db).of(FIELD), new Meter(ctx)),
        );
        collects.push(spent);
        if (!result) break;
      }
    }
  }

  /** Device `w` takes every entry up to the head: its own placed as its own, the others applied. */
  learn(w: number): void {
    const device = this.devices[w] as Device;
    const rows = [...this.deployment.tables.table("logPages").docs.values()]
      .flatMap(
        (page) =>
          page.rows as {
            seq: number;
            base: number;
            pin?: number;
            clock?: number;
            changes?: ArrayBuffer;
            entry: ArrayBuffer;
          }[],
      )
      .filter((row) => row.seq > device.known)
      .sort((a, b) => a.seq - b.seq);
    for (const row of rows) {
      const entry = decodeEntry(Bytes.of(row.entry));
      const owner = entry.headOf?.writer ?? entry.writer;
      if (owner.equals(device.writer)) {
        // Its records before this entry's settled with none (no entry, or a refusal): they leave.
        const counter = entry.headOf?.counter ?? entry.counter;
        const at = device.inflight.findIndex((held) => held.counter === counter);
        const rec = device.inflight[at];
        device.inflight.splice(0, at + 1);
        const head = entry.headOf !== undefined;
        device.field.place(
          head ? decodeResolved(Bytes.of(row.changes ?? new ArrayBuffer(0))) : (rec?.edits ?? []),
          {
            writer: device.writer,
            base: row.base,
            pin: row.pin ?? row.base,
            seq: row.seq,
            own: true,
            names: true,
          },
          new Mint(entry.writer, head ? 0 : (rec?.clock ?? 0)),
        );
      } else
        entry.resolved.forEach((op, index) =>
          device.field.apply(op, new Tag(row.seq, index), entry.headOf?.writer),
        );
      device.known = row.seq;
    }
    device.field.expire(device.writer, device.pin);
  }

  /**
   * Device `w`, every record it pushed placed and learned, takes a fresh writer under its root (a
   * copy of its store pushed under its replica): the records it holds unpushed move to the fresh
   * writer, each id they minted renamed to it, its old writer's runs and overrides become the fresh
   * writer's own, and the old writer's pin goes.
   */
  async rotate(w: number): Promise<void> {
    const device = this.devices[w] as Device;
    const old = device.writer;
    device.reclaims += 1;
    const fresh = Writer.replica(`${old.hex}r${device.reclaims}`);
    const from = device.inflight[0]?.clock ?? device.clock;
    const rename = (id: Ident): Ident =>
      id.writer.equals(old) && id.clock >= from ? new Ident(fresh, id.clock) : id;
    const optional = (id: Ident | undefined): Ident | undefined =>
      id === undefined ? undefined : rename(id);
    const range = (held: Range): Range => ({
      first: rename(held.first),
      last: rename(held.last),
      frame: held.frame,
    });
    const form = (held: EditForm): EditForm => {
      if (held.kind === "mark")
        return {
          kind: "mark",
          edit: new MarkEdit(range(held.edit.range), held.edit.key, held.edit.value),
        };
      if (held.kind === "text")
        return {
          kind: "text",
          edit:
            held.edit.kind === "insert"
              ? {
                  ...held.edit,
                  left: optional(held.edit.left),
                  first: rename(held.edit.first),
                }
              : { kind: "delete", range: range(held.edit.range) },
        };
      if (held.kind === "list") {
        const edit = held.edit;
        return {
          kind: "list",
          edit:
            edit.kind === "retract"
              ? { kind: "retract", range: range(edit.range) }
              : edit.kind === "place"
                ? {
                    ...edit,
                    parent: optional(edit.parent),
                    left: optional(edit.left),
                  }
                : {
                    kind: "move",
                    item: rename(edit.item),
                    leaves: rename(edit.leaves),
                    parent: optional(edit.parent),
                    left: optional(edit.left),
                    value: edit.value,
                  },
        };
      }
      return held;
    };
    for (const [at, rec] of device.inflight.entries())
      device.inflight[at] = {
        ...rec,
        edits: rec.edits.map(
          (edit) =>
            new Edit(
              edit.path.map((step) => ("item" in step ? { item: rename(step.item) } : step)),
              form(edit.form),
            ),
        ),
      };
    device.writer = fresh;
    device.field.reclaim(old, fresh);
    this.reclaimed += 1;
    await this.deployment.run("unpin", async (ctx: MutationCtx) => {
      for (const pin of await ctx.db
        .query("pins")
        .withIndex("by_writer_and_field", (q) => q.eq("writer", old.hex).eq("field", FIELD))
        .collect())
        await ctx.db.delete(pin._id);
    });
  }

  /** Every device's pin, as its push carries it. */
  async pins(): Promise<void> {
    await this.deployment.run("pin", async (ctx: MutationCtx) => {
      for (const device of this.devices) {
        const held = await ctx.db
          .query("pins")
          .withIndex("by_writer_and_field", (q) =>
            q.eq("writer", device.writer.hex).eq("field", FIELD),
          )
          .unique();
        if (held === null)
          await ctx.db.insert("pins", { field: FIELD, writer: device.writer.hex, seq: device.pin });
        else if (held.seq !== device.pin) await ctx.db.patch(held._id, { seq: device.pin });
      }
    });
  }

  /** The head's value and root, read whole from its version. */
  async head(): Promise<{ readonly value: Value; readonly root: string }> {
    const { result } = await this.deployment.run("head", async (ctx: MutationCtx) => {
      const doc = await ctx.db
        .query("heads")
        .withIndex("by_field", (q) => q.eq("field", FIELD))
        .unique();
      if (doc === null) throw new Error("no head");
      const reach = await new Kinds(ctx.db, FIELD, this.kind).open(Kinds.head(doc));
      const head = await reach.run((field) => ({
        json: field.json(),
        value: field.value(),
        root: Bytes.hex(field.root(new Hashes())),
      }));
      const rendered = await Rope.open(ctx.db, doc).value();
      if (rendered !== head.json) throw new Error("the rendered copy is not the head's");
      if (!Values.equal(jsonToConvex(JSON.parse(rendered)), head.value))
        throw new Error("the rendered copy is not the head's value");
      return { value: head.value, root: head.root };
    });
    return result;
  }

  /** {@link Audited} over the head, a corrupted copy and a pass in slices. */
  async audit(): Promise<Record<string, unknown>> {
    const place = { table: "kinds", rowId: "k1", field: "value" };
    const clean = await this.deployment.run("audit", (ctx: MutationCtx) =>
      new Audit(ctx).field(FIELD, false),
    );
    const nodes = await this.deployment.run(
      "audit nodes",
      async (ctx: MutationCtx) =>
        (
          await ctx.db
            .query("rendered")
            .withIndex("by_ref_and_part", (q) => q.eq("ref", FIELD).gt("part", 0))
            .collect()
        ).length,
    );
    await this.deployment.run("audit corrupt", async (ctx: MutationCtx) => {
      const leaves = (
        await ctx.db
          .query("rendered")
          .withIndex("by_ref_and_part", (q) => q.eq("ref", FIELD).gt("part", 0))
          .collect()
      ).filter((doc) => "part" in doc && doc.text !== undefined && doc.text !== "");
      const leaf = leaves[Math.floor(leaves.length / 2)];
      if (leaf !== undefined && "text" in leaf && leaf.text !== undefined)
        await ctx.db.patch(leaf._id, { text: `\u0001${leaf.text.slice(1)}` });
      else {
        const head = await new Writes(ctx.db).row(FIELD);
        if (head?.rendered?.text !== undefined && head.rendered.text !== "")
          await ctx.db.patch(head._id, {
            rendered: { ...head.rendered, text: `\u0001${head.rendered.text.slice(1)}` },
          });
      }
    });
    const found = await this.deployment.run("audit found", (ctx: MutationCtx) =>
      new Audit(ctx).field(FIELD, false),
    );
    const doc = await this.deployment.run("audit head", (ctx: MutationCtx) =>
      new Writes(ctx.db).row(FIELD),
    );
    const need = doc.result === null ? undefined : Audit.need(doc.result, true);
    const repaired = await this.deployment.run("audit repair", (ctx: MutationCtx) =>
      new Audit(ctx).field(FIELD, true),
    );
    const again = await this.deployment.run("audit again", (ctx: MutationCtx) =>
      new Audit(ctx).field(FIELD, false),
    );
    const rows = await this.deployment.run(
      "audit rows",
      async (ctx: MutationCtx) => (await ctx.db.query("audits").collect()).length,
    );
    await this.head();
    const spent = repaired.spent;

    await this.deployment.run("audit fakes", async (ctx: MutationCtx) => {
      for (const field of ["a|fake", "z|fake"])
        await ctx.db.insert("heads", Writes.empty(field, undefined, place));
    });
    const slices: (string | null)[] = [];
    let work: { pass: "audit"; repair: boolean; after?: string } | null = {
      pass: "audit",
      repair: true,
    };
    while (work !== null && slices.length < 10) {
      const current: { pass: "audit"; repair: boolean; after?: string } = work;
      const out = await this.deployment.run("audit slice", async (ctx: MutationCtx) => {
        let calls = 0;
        const meta = {
          getTransactionMetrics: async () => {
            const metrics = await ctx.meta.getTransactionMetrics();
            calls += 1;
            if (calls <= 2) return metrics;
            return Object.fromEntries(
              Object.entries(metrics).map(([name, metric]) => [
                name,
                { used: metric.used, remaining: -1 },
              ]),
            );
          },
        };
        return await new Audit({ ...ctx, meta } as MutationCtx).step(current);
      });
      slices.push(out.result === null ? null : (out.result.after ?? ""));
      work = out.result === null ? null : { ...current, ...out.result };
    }
    return {
      nodes: nodes.result,
      cleanMatch: clean.result?.match ?? null,
      foundMatch: found.result?.match ?? null,
      foundAt: found.result?.at ?? null,
      repairedMatch: again.result?.match ?? null,
      rows: rows.result,
      bounded:
        need !== undefined &&
        spent.documentsRead <= (need.documentsRead ?? 0) &&
        spent.bytesRead <= (need.bytesRead ?? 0) &&
        spent.databaseQueries <= (need.databaseQueries ?? 0),
      need,
      spent: {
        documentsRead: spent.documentsRead,
        bytesRead: spent.bytesRead,
        databaseQueries: spent.databaseQueries,
        documentsWritten: spent.documentsWritten,
        bytesWritten: spent.bytesWritten,
      },
      slices,
    };
  }

  /**
   * `writers` devices each type `steps` mutations of kind `name`, drawn from `seed`, pushing every
   * `every` records and learning the head before their next; every device must end on the head.
   */
  static async run(
    name: string,
    writers: number,
    steps: number,
    every: number,
    seed: number,
    diverge = 0,
    reclaim = 0,
  ): Promise<Record<string, unknown>> {
    const kind = named(name);
    if (kind === undefined) throw new Error(`no kind ${name}`);
    const simulation = new Kinds3(name, kind, writers);
    simulation.diverge = diverge;
    simulation.reclaim = reclaim;
    await simulation.start();
    let state = seed >>> 0;
    const draw = (): number => {
      state = (Math.imul(state, 1103515245) + 12345) >>> 0;
      return state;
    };
    let thrown: string | undefined;
    const pushed = simulation.devices.map(() => 0);
    const pushes = simulation.devices.map(() => 0);
    const grow = Number(process.env.EMBEDDED_AUDIT_GROW ?? 0);
    if (name === "tree")
      for (let done = 0; done < grow; done += 40) {
        simulation.write(0, (value) => [
          ...(Array.isArray(value) ? value : []),
          ...Array.from({ length: 40 }, (_, at) => ({
            v: (done + at) % 100,
            children: [
              { v: 1, children: [] },
              { v: 2, children: [{ v: 3, children: [] }] },
            ],
          })),
        ]);
        const device = simulation.devices[0] as Device;
        await simulation.push(0, pushed[0] ?? 0);
        await simulation.sequence();
        simulation.learn(0);
        await simulation.pins();
        pushed[0] = device.inflight.length;
      }
    try {
      for (let step = 0; step < steps; step++) {
        const w = draw() % writers;
        simulation.author(w, [draw(), draw(), draw(), draw()]);
        const device = simulation.devices[w] as Device;
        if (device.inflight.length - (pushed[w] ?? 0) >= every) {
          pushes[w] = (pushes[w] ?? 0) + 1;
          // A reclaim's device holds its last record back: authored while the others were in
          // flight, it moves to the fresh writer and is pushed under it.
          const reclaiming = reclaim > 0 && (pushes[w] ?? 0) % reclaim === 0;
          const held = reclaiming ? device.inflight.length - 1 : device.inflight.length;
          await simulation.push(w, pushed[w] ?? 0, held);
          await simulation.sequence();
          simulation.learn(w);
          pushed[w] = reclaiming ? 0 : device.inflight.length;
          if (reclaiming) {
            await simulation.rotate(w);
            await simulation.pins();
            await simulation.push(w, 0);
            pushed[w] = device.inflight.length;
          }
          await simulation.pins();
        }
      }
      for (const [w, device] of simulation.devices.entries())
        if (device.inflight.length > (pushed[w] ?? 0)) {
          await simulation.push(w, pushed[w] ?? 0);
          pushed[w] = device.inflight.length;
        }
      await simulation.sequence();
      for (const w of simulation.devices.keys()) simulation.learn(w);
    } catch (error) {
      thrown =
        error instanceof Error ? (error.stack ?? error.message).slice(0, 3000) : String(error);
    }
    const head = thrown === undefined ? await simulation.head() : undefined;
    const audited = head === undefined ? undefined : await simulation.audit();
    const agreed =
      head !== undefined &&
      audited?.cleanMatch !== false &&
      audited?.repairedMatch !== false &&
      audited?.rows === 0 &&
      audited.bounded === true &&
      simulation.devices.every(
        (device) =>
          Values.equal(device.field.value(), head.value) &&
          Bytes.hex(device.field.root(new Hashes())) === head.root,
      );
    if (process.env.EMBEDDED_KINDS3_SHOW === "1")
      console.error(
        JSON.stringify({
          head: head?.value ?? null,
          devices: simulation.devices.map((device) => device.field.value()),
        }),
      );
    return {
      kind: name,
      writers,
      steps,
      every,
      seed,
      ...simulation.outcomes,
      reclaimed: simulation.reclaimed,
      thrown: thrown ?? null,
      audited: audited ?? null,
      agreed,
    };
  }
}
