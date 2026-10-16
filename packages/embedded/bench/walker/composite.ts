import { ConvexError, type Value } from "convex/values";

import { Writer } from "../../src/sequence/id";
import type { Kind } from "../../src/sequence/schema";
import { Diff } from "../../src/sequence/diff";
import { decodeEntry, decodeResolved, type Record as Pushed } from "../../src/sequence/op";
import { Field } from "../../src/sequence/v2/field";
import { FOLD } from "../../src/sequence/v2/integrate";
import { Mint } from "../../src/sequence/v2/mint";
import type { Edit } from "../../src/sequence/v2/ops";
import { Tag } from "../../src/sequence/v2/tag";
import { Hashes } from "../../src/sequence/v2/view";
import { Values } from "../../src/sequence/values";
import type { Id, MutationCtx } from "../../src/component/server";
import { Base } from "../../src/component/sequenced/base";
import { Bytes } from "../../src/component/sequenced/bytes";
import { Compile } from "../../src/component/sequenced/compile";
import { Composite } from "../../src/component/sequenced/composite";
import { Floors } from "../../src/component/sequenced/floors";
import { Kinds } from "../../src/component/sequenced/kinds";
import { Retention } from "../../src/component/sequenced/retention";
import { Writes } from "../../src/component/sequenced/writes";
import { Meter } from "../../src/component/meter";
import { Apps } from "./apps";
import { Deployment, type Spent } from "./deployment";
import { named } from "./kinds";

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

const FIELD = "kinds|k1|value";
const SECRET = new Uint8Array(32).fill(7);

/** A device holding a field of any kind but text on the v2 `Field`, as the store holds it. */
class Device {
  readonly field: Field;
  known = 0;
  next = 0;
  clock = 0;
  readonly inflight: Rec[] = [];

  constructor(
    kind: Kind,
    readonly writer: Writer,
  ) {
    this.field = new Field(kind);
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
 * The component's text-free path over an in-memory deployment (wave 3): devices on the v2 `Field`
 * author records by the write law, push them through `Base` and `Compile`, and the sequencer
 * places them with `Composite`; each device learns the log as a feed delivers it, its own entries
 * placed as its own and every other applied. Every device must end on the head's value and root.
 */
export class Kinds3 {
  readonly deployment = new Deployment();
  readonly devices: Device[];
  readonly outcomes = { merge: 0, head: 0, none: 0, rejected: 0 };
  /** Every `diverge`-th record's run writes otherwise than its device did (a Head); 0 for none. */
  diverge = 0;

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

  /** Device `w` pushes every record it holds unpushed, one call. */
  async push(w: number, from: number): Promise<Spent> {
    const device = this.devices[w] as Device;
    const { spent } = await this.deployment.run("push", async (ctx: MutationCtx) => {
      const base = new Base(ctx.db, SECRET);
      for (const rec of device.inflight.slice(from)) await this.#push(ctx, base, device, rec);
    });
    return spent;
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

  async #read(base: Base, device: Device, rec: Rec): ReturnType<Base["read"]> {
    return base.read(
      FIELD,
      this.kind,
      device.writer.bytes,
      rec.base,
      [],
      new Map(),
      true,
      { since: rec.since, counter: rec.counter },
      true,
    );
  }

  async #push(ctx: MutationCtx, base: Base, device: Device, rec: Rec): Promise<void> {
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
      const held = await Composite.open(
        ctx.db,
        FIELD,
        this.kind,
        Bytes.of(read.state ?? new ArrayBuffer(0)),
      );
      try {
        written = Apps.mutate(this.name, held.value(), Apps.diverge(rec.params));
      } catch {
        // The app's mutation reads a shape `B` may not hold yet: it writes the device's value.
      }
    }
    let compiled;
    try {
      compiled = await Compile.of(ctx.db, record, device.writer, [
        { field: FIELD, kind: this.kind, base: read, written },
      ]);
    } catch (error) {
      if (!(error instanceof ConvexError)) throw error;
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
          new Retention(ctx).collect(FIELD, await new Floors(ctx.db).of(FIELD), new Meter(ctx)),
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
      const { field } = await new Kinds(ctx.db, FIELD, this.kind).open(Kinds.head(doc));
      return { value: field.value(), root: Bytes.hex(field.root(new Hashes())) };
    });
    return result;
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
  ): Promise<Record<string, unknown>> {
    const kind = named(name);
    if (kind === undefined) throw new Error(`no kind ${name}`);
    const simulation = new Kinds3(name, kind, writers);
    simulation.diverge = diverge;
    await simulation.start();
    let state = seed >>> 0;
    const draw = (): number => {
      state = (Math.imul(state, 1103515245) + 12345) >>> 0;
      return state;
    };
    let thrown: string | undefined;
    const pushed = simulation.devices.map(() => 0);
    try {
      for (let step = 0; step < steps; step++) {
        const w = draw() % writers;
        simulation.author(w, [draw(), draw(), draw(), draw()]);
        const device = simulation.devices[w] as Device;
        if (device.inflight.length - (pushed[w] ?? 0) >= every) {
          await simulation.push(w, pushed[w] ?? 0);
          pushed[w] = device.inflight.length;
          await simulation.sequence();
          simulation.learn(w);
          pushed[w] = device.inflight.length;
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
    const agreed =
      head !== undefined &&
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
      thrown: thrown ?? null,
      agreed,
    };
  }
}
