/**
 * The component's text path in one process (gates G5–G13): devices typing a trace as records of the
 * v2 engine, each pushed through the component's own classes over an in-memory deployment that
 * counts every transaction (`deployment.ts`), the sequencer placing them in batches, and every
 * device learning the log as the feed carries it. Prints one JSON line per run: convergence,
 * outcomes, and what pushes and batches read and wrote.
 */
import { decodeRoots } from "../../src/sequence/v2/roots";
import { decodeEntry } from "../../src/sequence/op";
import type { Value } from "convex/values";
import { createHash } from "node:crypto";

import { EmbeddedInvariantError } from "../../src/lib/error";
import { Id, Writer } from "../../src/sequence/id";
import type { Kind } from "../../src/sequence/schema";
import { Diff } from "../../src/sequence/diff";
import type { Change, Record as Pushed } from "../../src/sequence/op";
import { Collect } from "../../src/sequence/v2/collect";
import { Lane } from "../../src/sequence/v2/lane";
import { FOLD } from "../../src/sequence/v2/integrate";
import { Mint } from "../../src/sequence/v2/mint";
import { Edit } from "../../src/sequence/v2/ops";
import { Tag } from "../../src/sequence/v2/tag";
import { Text } from "../../src/sequence/v2/text";
import { Hashes } from "../../src/sequence/v2/view";
import type { Doc, Id as Key, MutationCtx } from "../../src/component/server";
import { Branch } from "../../src/component/sequenced/branch";
import { Named, Standing } from "../../src/component/sequenced/standing";
import { Bytes } from "../../src/component/sequenced/bytes";
import { Ancestry } from "../../src/component/sequenced/ancestry";
import { Base } from "../../src/component/sequenced/base";
import { Compile } from "../../src/component/sequenced/compile";
import { Folds } from "../../src/component/sequenced/folds";
import { Ids } from "../../src/component/sequenced/ids";
import { Place } from "../../src/component/sequenced/place";
import { Floors } from "../../src/component/sequenced/floors";
import { Sweeps } from "../../src/component/sequenced/sweeps";
import { Rows } from "../../src/component/sequenced/rows";
import type { Row } from "../../src/component/sequenced/fields";
import { Meter } from "../../src/component/meter";
import { Store } from "../../src/component/sequenced/store";
import { Texts } from "../../src/component/sequenced/texts";
import { Writes } from "../../src/component/sequenced/writes";
import { Deployment, Spent } from "./deployment";
import type { Purge } from "../../../../docs/spec/fields/drops.yaml";
import type { Collected, Snapshot } from "../../../../docs/spec/fields/feeds.yaml";
import type { Mismatch } from "../../../../docs/spec/fields/ids.yaml";

interface Txn {
  readonly patches: readonly (readonly [number, number, string])[];
}

/** An offline drain's spend: each call's and each cursor write's, and the records folded in each. */
interface Drain {
  readonly records: number;
  readonly calls: Spent[];
  readonly folds: Spent[];
  /** Records folded into a push's `B`, and into a cursor. */
  applications: number;
  folded: number;
}

/** A record in flight: its counter, base, edits and the value its device wrote. */
interface Rec {
  readonly counter: number;
  readonly base: number;
  /** The oldest of its device's records in flight when it was authored, or its own counter. */
  readonly since: number;
  /** Its floor: its base, or lower, the floor of a record in flight when it was authored. */
  readonly pin: number;
  readonly clock: number;
  readonly edits: readonly Edit[];
  readonly written: Value;
}

const FIELD = "notes|n1|body";
/** `EMBEDDED_RICH`: the field is a rich text, its writers marking a span every third record. */
const RICH = process.env.EMBEDDED_RICH === "1";
const KIND: Kind | undefined = RICH ? { kind: "rich" } : undefined;

const SECRET = new Uint8Array(32).fill(7);

interface Dropped {
  readonly atoms: ReadonlyMap<string, readonly [Writer, number, number, number]>;
  readonly floor: number;
  readonly least: number;
  readonly due: number;
  readonly released: number;
  readonly overrides: Text["overrides"];
}

class Device {
  text = RICH ? Text.rich(0) : new Text(0);
  mint: Mint;
  known = 0;
  next = 0;
  readonly inflight: Rec[] = [];
  /** Its replica's root, which every writer a reclaim gives it keeps. */
  readonly root: string;
  reclaims = 0;

  constructor(public writer: Writer) {
    this.mint = new Mint(writer, 0);
    this.root = writer.hex;
  }

  /** The pin it would send: the lowest floor of its records in flight, or the seq it holds. */
  get pin(): number {
    let pin = this.known;
    for (const rec of this.inflight) pin = Math.min(pin, rec.pin);
    return pin;
  }

  /** Its overlay so far, and the records in flight it folded; a learn starts it again. */
  #overlay: { text: Text; folded: number; careful: boolean } | undefined;

  /** Its `B`: canonical with every record in flight folded as its own, but one whose ids do not hold ({@link Mismatch}). */
  overlay(): Text {
    let overlay = this.#overlay ?? { text: this.text.clone(), folded: 0, careful: false };
    this.#overlay = overlay;
    for (; overlay.folded < this.inflight.length; overlay.folded++) {
      const rec = this.inflight[overlay.folded] as Rec;
      const text = overlay.careful ? overlay.text.clone() : overlay.text;
      try {
        const op = { next: 0 };
        for (const edit of rec.edits)
          if (edit.form.kind === "text" || edit.form.kind === "mark")
            text.place(
              edit.form,
              {
                writer: this.writer,
                base: rec.base,
                pin: rec.pin,
                seq: FOLD + overlay.folded,
                own: true,
                names: false,
              },
              op,
            );
        overlay.text = text;
      } catch (error) {
        if (!(error instanceof EmbeddedInvariantError)) throw error;
        if (!overlay.careful) {
          overlay = { text: this.text.clone(), folded: -1, careful: true };
          this.#overlay = overlay;
        }
      }
    }
    return overlay.text;
  }

  /** Take `rec` in flight: its resolve already applied it to the overlay. */
  take(rec: Rec): void {
    this.inflight.push(rec);
    if (this.#overlay !== undefined) this.#overlay.folded += 1;
  }

  /** Forget the overlay once the device's canonical text moved. */
  moved(): void {
    this.#overlay = undefined;
  }

  /** {@link Snapshot}: the head's `text` at `seq`, its records the open names placed. */
  install(text: Text, seq: number, queued: ReadonlySet<number>): void {
    this.text = text;
    this.known = seq;
    this.inflight.splice(
      0,
      this.inflight.length,
      ...this.inflight.filter((rec) => queued.has(rec.counter)),
    );
    this.installs += 1;
    this.moved();
  }

  installs = 0;
}

export class Simulation {
  readonly deployment = new Deployment();
  readonly devices: Device[];
  readonly outcomes = { merge: 0, head: 0, none: 0 };
  readonly push = new Spent();
  readonly batch = new Spent();
  pushes = 0;
  reclaimed = 0;
  /** Every queued write's compiled bytes, in push order: a cut drain must queue what an uncut one does. */
  readonly digest = createHash("sha256");
  /** The counters whose run on the deployment writes otherwise than its device did. */
  otherwise = new Set<number>();
  /** Devices away with their pins released, which hold no floor. */
  readonly away = new Set<number>();
  readonly lost = new Set<number>();
  unforced = 0;
  /** Bytes of the frames the pushes' tokens carried. */
  frame = 0;
  batches = 0;

  constructor(
    writers: number,
    private readonly k: number,
  ) {
    this.devices = Array.from({ length: writers }, (_, at) => new Device(Writer.replica(`d${at}`)));
  }

  async start(): Promise<void> {
    await this.deployment.run("start", (ctx: MutationCtx) =>
      new Writes(ctx.db).start(FIELD, KIND, { table: "notes", rowId: "n1", field: "body" }),
    );
    await this.pins();
  }

  /** Device `w` types `patches` as one record, pushed at once. */
  async author(w: number, patches: Txn["patches"]): Promise<void> {
    const device = this.devices[w] as Device;
    const rec = Simulation.#record(device, patches);
    if (rec === undefined) return;
    const { spent } = await this.deployment.run("push", async (ctx: MutationCtx) =>
      this.#push(ctx, new Base(ctx.db, SECRET), device, rec),
    );
    this.push.add(spent);
    device.take(rec);
    if (device.inflight.length >= this.k) await this.sequence(w);
  }

  /** `patches` as one record on the device's overlay, authored by the write law. */
  static #record(device: Device, patches: Txn["patches"]): Rec | undefined {
    const overlay = device.overlay();
    const before = Array.from(overlay.render());
    const after = [...before];
    for (const [index, remove, insert] of patches) {
      const pos = Math.min(index, after.length);
      after.splice(pos, Math.min(remove, after.length - pos), ...Array.from(insert));
    }
    // The device authors by the write law, as the deployment compiles: a diff of the value.
    const written: Value = RICH
      ? {
          marks: Simulation.#marked(overlay, patches, after.length, device.next),
          text: after.join(""),
        }
      : after.join("");
    const changes: Change[] = RICH
      ? Diff.richChanges({ text: before.join(""), marks: Branch.marks(overlay) ?? [] }, written)
      : Diff.textChanges(before.join(""), after.join(""));
    if (changes.length === 0) return undefined;
    const clock = device.mint.clock;
    const edits = overlay
      .resolve(
        changes,
        {
          writer: device.writer,
          base: device.known,
          pin: device.pin,
          seq: FOLD + device.inflight.length,
          own: true,
          names: false,
        },
        device.mint,
      )
      .map((form) => new Edit([], form));
    if (edits.length === 0) return undefined;
    return {
      since: device.inflight[0]?.counter ?? device.next,
      counter: device.next++,
      base: device.known,
      pin: device.pin,
      clock,
      edits,
      written,
    };
  }

  /**
   * A rich record's written marks: the overlay's carried through `patches` (none on what they
   * insert), and every third record a mark of its own over a span of the text.
   */
  static #marked(
    overlay: Text,
    patches: Txn["patches"],
    len: number,
    counter: number,
  ): { from: number; to: number; key: string; value: Value }[] {
    let marks = (Branch.marks(overlay) ?? []).map((mark) => ({ ...mark }));
    let size = overlay.order.visible;
    for (const [index, remove, insert] of patches) {
      const pos = Math.min(index, size);
      const gone = Math.min(remove, size - pos);
      const added = Array.from(insert).length;
      const from = (x: number) => (x < pos ? x : x < pos + gone ? pos + added : x - gone + added);
      const to = (x: number) => (x <= pos ? x : x < pos + gone ? pos : x - gone + added);
      marks = marks
        .map((mark) => ({ ...mark, from: from(mark.from), to: to(mark.to) }))
        .filter((mark) => mark.from < mark.to);
      size += added - gone;
    }
    if (counter % 3 === 2 && len > 0) {
      const from = Math.floor(len / 3);
      marks.push({
        from,
        to: Math.min(len, from + 4),
        key: counter % 2 === 0 ? "b" : "i",
        value: true,
      });
    }
    return marks;
  }

  /**
   * G13 and G5: device `w` types `txns` offline, then pushes them in calls of `call` records, each
   * one transaction whose reads share one `Base`; a call that leaves records behind hands its fold
   * on (`Folds.write`, `sequencer.fold`). Then the sequencer places them all.
   */
  async offline(w: number, txns: readonly Txn[], call: number): Promise<Drain> {
    const device = this.devices[w] as Device;
    const recs: Rec[] = [];
    for (const txn of txns) {
      const rec = Simulation.#record(device, txn.patches);
      if (rec === undefined) continue;
      device.take(rec);
      recs.push(rec);
    }
    const drain: Drain = { records: recs.length, calls: [], folds: [], applications: 0, folded: 0 };
    const fold = Branch.fold;
    let counting: "applications" | "folded" = "applications";
    Branch.fold = (...args) => {
      drain[counting] += 1;
      fold(...args);
    };
    try {
      for (let at = 0; at < recs.length; at += call) {
        const slice = recs.slice(at, at + call);
        counting = "applications";
        const { spent } = await this.deployment.run("call", async (ctx: MutationCtx) => {
          const base = new Base(ctx.db, SECRET);
          for (const rec of slice) await this.#push(ctx, base, device, rec);
        });
        drain.calls.push(spent);
        if (at + call >= recs.length) break;
        counting = "folded";
        const last = slice.at(-1) as Rec;
        const folded = await this.deployment.run("fold", async (ctx: MutationCtx) =>
          Folds.write(ctx, FIELD, device.writer, last.base, last.since, last.counter),
        );
        drain.folds.push(folded.spent);
      }
    } finally {
      Branch.fold = fold;
    }
    await this.sequence(w);
    return drain;
  }

  /** One record's push: `B` read, compiled and queued. */
  async #push(ctx: MutationCtx, base: Base, device: Device, rec: Rec): Promise<void> {
    await Ancestry.file(ctx.db, device.root, device.writer);
    const read = await base.read(FIELD, KIND, device.writer.bytes, rec.base, new Map(), {
      since: rec.since,
      counter: rec.counter,
    });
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
    // A record `otherwise` names is one the deployment's run of its handler writes otherwise.
    const written =
      this.otherwise.has(rec.counter) && typeof rec.written === "string"
        ? `${rec.written}!`
        : rec.written;
    const compiled = await Compile.of(ctx.db, record, device.writer, [
      { field: FIELD, base: read, written },
    ]);
    this.outcomes[compiled.outcome] += 1;
    this.frame += read.frame?.byteLength ?? 0;
    for (const write of compiled.queued) {
      this.digest.update(write.changes);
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
      const entry = await ctx.db.insert("queue", {
        field: write.field,
        record: id,
        hex: device.writer.hex,
        counter: rec.counter,
        needs: write.needs,
      });
      for (const { writer, clock } of write.named ?? [])
        await ctx.db.insert("queueNames", { field: write.field, writer, clock, entry });
    }
    this.pushes += 1;
  }

  /** The sequencer places what is queued; device `w` then learns the head. */
  async sequence(w: number): Promise<void> {
    for (;;) {
      const queued = [...this.deployment.tables.table("queue").docs.values()];
      if (queued.length === 0) break;
      const watch = this.audit ? await this.#dropped() : undefined;
      const placed = await this.deployment.run("batch", async (ctx: MutationCtx) => {
        const doc = await ctx.db
          .query("heads")
          .withIndex("by_field", (q) => q.eq("field", FIELD))
          .unique();
        if (doc === null) throw new Error("no head");
        const waiting = [];
        for (const { _id } of queued.slice(0, 32)) {
          const held = await ctx.db.get(_id as Key<"queue">);
          const record = held === null ? null : await ctx.db.get(held.record);
          if (held !== null && record !== null) waiting.push({ record, entry: held._id });
        }
        await new Place(ctx, undefined).batch(doc, waiting);
      });
      this.batches += 1;
      this.batch.add(placed.spent);
      await this.collect();
      if (watch !== undefined) await this.#purged(watch);
      if (this.audit) await this.#audit();
    }
    await this.follow(w);
    await this.pins();
  }

  /** `EMBEDDED_NAMED_AUDIT=1`: check the head's tracks rows after every batch (`#audit`). */
  static readonly AUDIT = process.env.EMBEDDED_NAMED_AUDIT === "1";
  audit = Simulation.AUDIT;
  /** What the audit checked: dropped runs, those an entry names, answers that parted, runs purged. */
  readonly audited = {
    batches: 0,
    dropped: 0,
    named: 0,
    outside: 0,
    parted: 0,
    least: 0,
    purged: 0,
    violations: 0,
    due: 0,
    shadowed: 0,
    released: 0,
    unreleased: 0,
    standing: false,
  };
  violation: string | undefined;

  async #open(ctx: MutationCtx, standing: Standing): Promise<{ doc: Doc<"heads">; text: Text }> {
    const doc = await ctx.db
      .query("heads")
      .withIndex("by_field", (q) => q.eq("field", FIELD))
      .unique();
    if (doc?.roots === undefined) throw new Error("no head");
    const roots = decodeRoots(Bytes.of(doc.roots));
    const store = new Store(ctx.db, FIELD, "", doc.seq);
    const descent = await Branch.open(
      store,
      roots,
      { overrides: [], marks: [] },
      Texts.of(doc.kind) === "rich",
      new Ids(store, doc.seq),
      standing,
    );
    const stack = Store.tops(roots).filter((key) => key.position.tree === "order");
    for (;;) {
      const key = stack.pop();
      if (key === undefined) break;
      const page = await store.fetch(key);
      descent.text.load(page, key);
      stack.push(...Store.children(page));
    }
    return { doc, text: descent.text };
  }

  async #every(ctx: MutationCtx): Promise<{ doc: Doc<"heads">; text: Text; standing: Standing }> {
    const writers = new Map<string, Writer>();
    for (const row of await ctx.db
      .query("tracks")
      .withIndex("by_field_and_seq", (q) => q.eq("field", FIELD))
      .collect())
      writers.set(row.writer, new Writer(Uint8Array.from(Buffer.from(row.writer, "hex"))));
    const doc = await ctx.db
      .query("heads")
      .withIndex("by_field", (q) => q.eq("field", FIELD))
      .unique();
    const standing = new Standing(ctx.db, FIELD, doc?.seq ?? 0);
    const open = await this.#open(ctx, standing);
    await standing.load(open.text, writers.values());
    return { ...open, standing };
  }

  async #dropped(): Promise<Dropped> {
    const { result } = await this.deployment.run("audit", async (ctx: MutationCtx) => {
      const { text } = await this.#every(ctx);
      const atoms = new Map<string, readonly [Writer, number, number, number]>();
      const floor = (await new Floors(ctx.db).row(FIELD))?.floor ?? 0;
      const least = text.overrides.least();
      let due = 0;
      let released = 0;
      for (const run of text.order.runs()) {
        if (run.dropped === undefined) continue;
        const named = text.overrides.names(run.first, run.len);
        const free = run.dropped <= Math.min(floor, least) && run.named <= floor && !named;
        for (let at = 0; at < run.len; at++) {
          const clock = run.first.clock + at;
          const key = `${run.first.writer.hex}:${clock}`;
          atoms.set(key, [run.first.writer, clock, run.dropped, run.named]);
          if (run.dropped <= floor && (run.dropped > least || named)) this.#held.add(key);
          if (free && this.#held.has(key)) released += 1;
          else if (free) due += 1;
        }
      }
      return { atoms, floor, least, due, released, overrides: text.overrides };
    });
    return result;
  }

  readonly #held = new Set<string>();

  /** {@link Purge}: a purged id was dropped and named at or below the floor, and at or below the least override's. */
  async #purged(before: Dropped): Promise<void> {
    const after = await this.#dropped();
    const limit = Math.min(after.floor, after.least);
    let run: [Writer, number, number, number, number] | undefined;
    const close = () => {
      if (run === undefined) return;
      const [writer, first, len, dropped, watermark] = run;
      this.audited.purged += len;
      for (let at = 0; at < len; at++)
        if (this.#held.delete(`${writer.hex}:${first + at}`)) this.audited.released += 1;
      const named = after.overrides.names(new Id(writer, first), len);
      const taken = named || dropped > limit || watermark > after.floor;
      if (taken && this.violation === undefined)
        this.violation = `batch ${this.audited.batches + 1}: run ${writer.hex}:${first}+${len} dropped at ${dropped}, named at ${watermark}, floor ${after.floor}, least ${after.least}, named by an override ${named}`;
      if (taken) this.audited.violations += 1;
      run = undefined;
    };
    for (const [key, [writer, clock, dropped, watermark]] of before.atoms) {
      if (after.atoms.has(key)) continue;
      if (
        run !== undefined &&
        run[0].equals(writer) &&
        run[1] + run[2] === clock &&
        run[3] === dropped &&
        run[4] === watermark
      )
        run[2] += 1;
      else {
        close();
        run = [writer, clock, 1, dropped, watermark];
      }
    }
    close();
    this.audited.due = after.due;
    this.audited.unreleased = after.released;
    this.audited.standing = Number.isFinite(after.least);
  }

  /**
   * The purge rule against the rows ({@link Purge}): for every dropped run of the head,
   * whether any standing override names its ids, as the index of every writer's rows answers it, as
   * the rows of writers not loaded answer it (`Standing`, nothing loaded), and as the head's order
   * carries it (`Lane.indexed`); and the least floor each answers. Any that part is counted.
   */
  async #audit(): Promise<void> {
    await this.deployment.run("audit", async (ctx: MutationCtx) => {
      const every = await this.#every(ctx);
      const all = every.text;
      const none = new Standing(ctx.db, FIELD, every.doc.seq);
      const ask = async <T>(question: () => T): Promise<T> => {
        for (;;)
          try {
            return question();
          } catch (error) {
            const named = Named.decode(error);
            if (named !== undefined) await none.page(named.first, named.len, new Meter(ctx));
            else if (!(await none.fetch(error))) throw error;
          }
      };
      const [carried] = Lane.indexed(all.order);
      const least = all.overrides.least();
      this.audited.batches += 1;
      for (const run of all.order.runs()) {
        if (run.dropped === undefined) continue;
        this.audited.dropped += 1;
        const loaded = all.overrides.names(run.first, run.len);
        const outside = await ask(() => none.names(run.first, run.len));
        const order = carried.names(run.first, run.len);
        if (loaded) this.audited.named += 1;
        if (loaded && run.dropped <= least) this.audited.shadowed += 1;
        if (outside) this.audited.outside += 1;
        if (loaded !== outside || loaded !== order) this.audited.parted += 1;
      }
      const answered = await ask(() => none.least());
      if (answered !== least || answered !== carried.least()) this.audited.least += 1;
    });
  }

  /** The collection slices a batch that moved the floor schedules, run until none remains. */
  async collect(): Promise<void> {
    this.deployment.jobs.length = 0;
    for (;;) {
      const { result } = await this.deployment.run("collect", async (ctx: MutationCtx) =>
        new Sweeps(ctx).collect(FIELD, await new Floors(ctx.db).of(FIELD), new Meter(ctx)),
      );
      if (!result) return;
    }
  }

  /** Devices whose text parted from the others' once every record settled. */
  readonly diverged = new Set<number>();

  /** Device `w` applies every entry up to the head: its own placed, the others applied. */
  learn(w: number): void {
    this.#learn(w);
  }

  /** Device `w` reads its feed: refused ({@link Collected}) or not holding ({@link Mismatch}), it installs a snapshot. */
  async follow(w: number): Promise<void> {
    if (!this.audit) return this.#learn(w);
    const device = this.devices[w] as Device;
    if (device.known >= (await this.#floor()))
      try {
        return this.#learn(w, true);
      } catch (error) {
        if (!(error instanceof EmbeddedInvariantError)) throw error;
      }
    await this.#install(w);
  }

  async #floor(): Promise<number> {
    const { result } = await this.deployment.run(
      "floor",
      async (ctx: MutationCtx) => (await new Floors(ctx.db).row(FIELD))?.floor ?? 0,
    );
    return result;
  }

  async #install(w: number): Promise<void> {
    const device = this.devices[w] as Device;
    const { result } = await this.deployment.run("snapshot", async (ctx: MutationCtx) => {
      const doc = await ctx.db
        .query("heads")
        .withIndex("by_field", (q) => q.eq("field", FIELD))
        .unique();
      if (doc?.roots === undefined) throw new Error("no head");
      const roots = decodeRoots(Bytes.of(doc.roots));
      const store = new Store(ctx.db, FIELD, "", doc.seq);
      const text = Text.open(0, roots, [], [], Texts.of(doc.kind) === "rich");
      const stack = Store.tops(roots);
      for (;;) {
        const key = stack.pop();
        if (key === undefined) break;
        const page = await store.fetch(key);
        text.load(page, key);
        stack.push(...Store.children(page));
      }
      const queued = new Set<number>();
      for (const entry of await ctx.db.query("queue").collect())
        if (entry.hex === device.writer.hex) queued.add(entry.counter);
      return { seq: doc.seq, text, queued };
    });
    if (!this.lost.has(w)) this.unforced += 1;
    device.install(result.text, result.seq, result.queued);
    Collect.expire(device.text, device.writer, device.pin);
  }

  diverge(w: number): void {
    this.diverged.add(w);
    this.away.add(w);
  }

  #learn(w: number, checked = false): void {
    const device = this.devices[w] as Device;
    const rows = [...this.deployment.tables.table("logPages").docs.values()]
      .flatMap((page) => page.rows as Row[])
      .filter((row) => row.seq > device.known)
      .sort((a, b) => a.seq - b.seq);
    for (const row of rows) {
      const entry = decodeEntry(Bytes.of(row.entry));
      const owner = entry.headOf?.writer ?? entry.writer;
      if (owner.equals(device.writer)) {
        const op = { next: 0 };
        // Its own entry is placed at the floor its record was authored at, as the sequencer did.
        const pin = device.inflight[0]?.pin ?? row.base;
        for (const edit of Rows.changes(row))
          if (edit.form.kind === "text" || edit.form.kind === "mark")
            device.text.place(
              edit.form,
              { writer: device.writer, base: row.base, pin, seq: row.seq, own: true, names: true },
              op,
            );
        device.inflight.shift();
      } else
        entry.resolved.forEach((op, index) => {
          if (op.form.kind === "drop")
            for (const [first, len] of op.form.runs)
              Collect.drop(device.text.order, first, len, row.seq);
          if (op.form.kind === "text" || op.form.kind === "mark")
            device.text.apply(op.form, new Tag(row.seq, index), entry.headOf?.writer);
        });
      device.known = row.seq;
      if (checked && entry.root !== undefined) {
        const root = device.text.root(new Hashes());
        if (root.some((byte, at) => byte !== entry.root?.[at]))
          throw new EmbeddedInvariantError("walker: a feed page whose root does not hold");
      }
    }
    Collect.expire(device.text, device.writer, device.pin);
    device.moved();
  }

  /** Every device's pin, as its push carries it: the lowest base it still stands on. */
  async pins(): Promise<void> {
    await this.deployment.run("pin", async (ctx: MutationCtx) => {
      for (const [w, device] of this.devices.entries()) {
        const held = await ctx.db
          .query("pins")
          .withIndex("by_writer_and_field", (q) =>
            q.eq("writer", device.writer.hex).eq("field", FIELD),
          )
          .unique();
        if (this.away.has(w)) {
          this.lost.add(w);
          if (held !== null) await ctx.db.delete(held._id);
        } else if (held === null)
          await ctx.db.insert("pins", { field: FIELD, writer: device.writer.hex, seq: device.pin });
        else if (held.seq !== device.pin) await ctx.db.patch(held._id, { seq: device.pin });
      }
    });
  }

  /** Whether the floor has reached the head and its last batch left nothing a drop or purge may take. */
  async drained(): Promise<boolean> {
    const { result } = await this.deployment.run("drained", async (ctx: MutationCtx) => {
      const head = await ctx.db
        .query("heads")
        .withIndex("by_field", (q) => q.eq("field", FIELD))
        .unique();
      const floor = await new Floors(ctx.db).row(FIELD);
      return (
        head !== null && floor !== null && head.swept === floor.floor && floor.floor >= head.seq - 1
      );
    });
    return result;
  }

  async drain(): Promise<void> {
    for (const [w, device] of this.devices.entries())
      if (device.inflight.length > 0) await this.sequence(w);
    for (const w of this.devices.keys()) this.learn(w);
  }

  /**
   * The quadratics audit's fourth item, held: `records` keystrokes typed offline and pushed in
   * calls of `call` records, answering the bytes the calls read and wrote a record. A record's
   * receipt is a document of its own, so a call costs its records, whatever their count.
   */
  static async receipts(records: number, call: number): Promise<{ read: number; written: number }> {
    const simulation = new Simulation(1, 1);
    await simulation.start();
    await simulation.author(0, [[0, 0, "a"]]);
    await simulation.drain();
    const txns: Txn[] = Array.from({ length: records }, (_, at) => ({
      patches: [[at + 1, 0, "b"]],
    }));
    const drained = await simulation.offline(0, txns, call);
    const spent = new Spent();
    for (const each of drained.calls) spent.add(each);
    return {
      read: Math.round(spent.bytesRead / drained.records),
      written: Math.round(spent.bytesWritten / drained.records),
    };
  }

  /**
   * A call its meter cut hands its fold on past a record of another field (`kinds`, which once
   * failed every such call untyped): the device types `a`, then `b` after it while `a` is in
   * flight; `a` settles, and the device writes another field, its record's `since` past `a`. One
   * call carries `b` and that record and is cut, so `sequencer.fold` writes the text's cursor at
   * `b`'s base, which lacks `a`: the cursor folds from `b`'s `since`, which holds `a`. Answers
   * whether the fold and the head held, the records the cursor folded, and the documents the fold
   * read.
   */
  static async handed(): Promise<{
    agreed: boolean;
    folded: number;
    read: number;
    text: string;
    error?: string;
  }> {
    const simulation = new Simulation(1, 1);
    await simulation.start();
    const device = simulation.devices[0];
    if (device === undefined) throw new Error("handed: no device");
    const [first, second] = ([[[0, 0, "a"]], [[1, 0, "b"]]] as const).map((patches) => {
      const rec = Simulation.#record(device, patches);
      if (rec !== undefined) device.take(rec);
      return rec;
    });
    if (first === undefined || second === undefined) throw new Error("handed: nothing typed");
    await simulation.deployment.run("push", async (ctx: MutationCtx) =>
      simulation.#push(ctx, new Base(ctx.db, SECRET), device, first),
    );
    await simulation.sequence(0);
    const other = { counter: device.next++, since: device.inflight[0]?.counter ?? device.next };
    await simulation.deployment.run("call", async (ctx: MutationCtx) =>
      simulation.#push(ctx, new Base(ctx.db, SECRET), device, second),
    );
    try {
      const { result: folded, spent } = await simulation.deployment.run(
        "fold",
        async (ctx: MutationCtx) => {
          await Folds.hand(ctx, device.writer, [second, other]);
          const row = await ctx.db
            .query("folds")
            .withIndex("by_field_and_writer", (q) =>
              q.eq("field", FIELD).eq("writer", device.writer.hex),
            )
            .unique();
          return row?.folded ?? 0;
        },
      );
      await simulation.sequence(0);
      const text = device.text.render();
      return { agreed: text === "ab", folded, read: spent.documentsRead, text };
    } catch (error) {
      return {
        agreed: false,
        folded: 0,
        read: 0,
        text: device.text.render(),
        error: error instanceof Error ? error.message : String(error),
      };
    }
  }

  /**
   * The quadratics audit's fifth item, held: a device pins the floor at the text's start while
   * another pastes `size` characters, deletes every fourth, and types 40 keystrokes, each record
   * its own batch; answers the documents a keystroke's batch reads. A drop's walk enters only
   * subtrees holding a tombstone the floor lets it take, so a batch costs its path, whatever the
   * deletions the floor holds.
   */
  static async tombstones(size: number): Promise<number> {
    const simulation = new Simulation(2, 1);
    await simulation.start();
    await simulation.author(0, [[0, 0, "a".repeat(size)]]);
    // A record's write is one hunk, so each tombstone is a record of its own.
    for (let at = size - 4; at >= 0; at -= 4) await simulation.author(0, [[at, 1, ""]]);
    const middle = Math.floor((size - size / 4) / 2);
    const read = simulation.batch.documentsRead;
    const batches = simulation.batches;
    for (let at = 0; at < 40; at++) await simulation.author(0, [[middle + at, 0, "x"]]);
    return +((simulation.batch.documentsRead - read) / (simulation.batches - batches)).toFixed(1);
  }
}
