/**
 * The component's text path in one process (gates G5–G13): devices typing a trace as records of the
 * v2 engine, each pushed through the component's own classes over an in-memory deployment that
 * counts every transaction (`deployment.ts`), the sequencer placing them in batches, and every
 * device learning the log as the feed carries it. Prints one JSON line per run: convergence,
 * outcomes, and what pushes and batches read and wrote.
 */
import { decodeRoots } from "../../src/sequence/v2/roots";
import { decodeEntry } from "../../src/sequence/op";
import { convexToJson, type Value } from "convex/values";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";

import { Id as Ident, Writer } from "../../src/sequence/id";
import type { Kind } from "../../src/sequence/schema";
import { Diff } from "../../src/sequence/diff";
import type { Change, Record as Pushed } from "../../src/sequence/op";
import { Collect } from "../../src/sequence/v2/collect";
import { Lane } from "../../src/sequence/v2/lane";
import { FOLD } from "../../src/sequence/v2/integrate";
import { Mint } from "../../src/sequence/v2/mint";
import { Edit, type TextEdit } from "../../src/sequence/v2/ops";
import { Tag } from "../../src/sequence/v2/tag";
import { Text } from "../../src/sequence/v2/text";
import { Hashes } from "../../src/sequence/v2/view";
import type { Id, MutationCtx } from "../../src/component/server";
import { Branch } from "../../src/component/sequenced/branch";
import { Standing } from "../../src/component/sequenced/standing";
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
/** `EMBEDDED_RECLAIM_SPLIT`: a reclaimed device pushes its moved records one call each. */
const SPLIT = process.env.EMBEDDED_RECLAIM_SPLIT === "1";
const KIND: Kind | undefined = RICH ? { kind: "rich" } : undefined;

/** What a text renders, for comparing: its string, or a rich text's value as JSON. */
const shown = (text: Text): string =>
  RICH ? JSON.stringify(convexToJson(text.value())) : text.render();
const SECRET = new Uint8Array(32).fill(7);

class Device {
  readonly text = RICH ? Text.rich(0) : new Text(0);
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
  #overlay: { text: Text; folded: number } | undefined;

  /** Its `B`: canonical with every record in flight folded as its own. */
  overlay(): Text {
    const overlay = this.#overlay ?? { text: this.text.clone(), folded: 0 };
    this.#overlay = overlay;
    for (; overlay.folded < this.inflight.length; overlay.folded++) {
      const rec = this.inflight[overlay.folded] as Rec;
      const op = { next: 0 };
      for (const edit of rec.edits)
        if (edit.form.kind === "text" || edit.form.kind === "mark")
          overlay.text.place(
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

  /**
   * The trace at `path`, typed here transaction by transaction on each device's overlay. A
   * concurrent trace's transactions are positioned on branches of its history (their `parents`),
   * which no device's overlay holds: typed here, they would author edits its history never made
   * (A1's text passes a field's 1 MiB bound within 300 transactions), so it is refused.
   */
  static #trace(path: string): { readonly txns: readonly Txn[] } {
    const read = JSON.parse(readFileSync(path, "utf8")) as {
      readonly kind?: string;
      readonly txns: readonly Txn[];
    };
    if (read.kind === "concurrent")
      throw new Error(
        `${path} is a concurrent trace, whose transactions no device's overlay holds`,
      );
    return read;
  }

  /** `patches` as one record on the device's overlay, authored by the write law. */
  static #record(device: Device, patches: Txn["patches"]): Rec | undefined {
    const overlay = device.overlay();
    const before = [...overlay.render()];
    const after = [...before];
    for (const [index, remove, insert] of patches) {
      const pos = Math.min(index, after.length);
      after.splice(pos, Math.min(remove, after.length - pos), ...insert);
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
      const added = [...insert].length;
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

  /**
   * G2's reclaim: device `w` types `txns` offline while its pushed records are placed, learns
   * them, then takes a fresh writer under its root (a copy of its store pushed under its replica):
   * the records it typed offline move to the fresh writer, each id they minted renamed to it, its
   * old writer's runs, overrides and marks become the fresh writer's own, and it pushes them: in
   * one call, or with `EMBEDDED_RECLAIM_SPLIT=1` one a call, each placed before the next is pushed,
   * so a later one's `B` stands below the batch that moved its old writer's rows to the fresh one.
   */
  async reclaim(w: number, txns: readonly Txn[]): Promise<void> {
    const device = this.devices[w] as Device;
    const moved: Rec[] = [];
    for (const txn of txns) {
      const rec = Simulation.#record(device, txn.patches);
      if (rec === undefined) continue;
      device.take(rec);
      moved.push(rec);
    }
    if (moved.length === 0) return;
    await this.sequence(w);
    const old = device.writer;
    device.reclaims += 1;
    const fresh = Writer.replica(`d${w}r${device.reclaims}`);
    const from = (moved[0] as Rec).clock;
    const rename = (id: Ident): Ident =>
      id.writer.equals(old) && id.clock >= from ? new Ident(fresh, id.clock) : id;
    const renamed = (edit: TextEdit): TextEdit =>
      edit.kind === "insert"
        ? {
            kind: "insert",
            left: edit.left === undefined ? undefined : rename(edit.left),
            first: rename(edit.first),
            text: edit.text,
          }
        : {
            kind: "delete",
            range: {
              first: rename(edit.range.first),
              last: rename(edit.range.last),
              frame: edit.range.frame,
            },
          };
    device.inflight.length = 0;
    for (const rec of moved)
      device.inflight.push({
        ...rec,
        edits: rec.edits.map((edit) =>
          edit.form.kind === "text"
            ? new Edit(edit.path, { kind: "text", edit: renamed(edit.form.edit) })
            : edit,
        ),
      });
    device.text.reclaim(old, fresh);
    device.writer = fresh;
    device.mint = new Mint(fresh, device.mint.clock);
    device.moved();
    await this.deployment.run("unpin", async (ctx: MutationCtx) => {
      for (const pin of await ctx.db
        .query("pins")
        .withIndex("by_writer_and_field", (q) => q.eq("writer", old.hex))
        .collect())
        await ctx.db.delete(pin._id);
    });
    await this.pins();
    const recs = [...device.inflight];
    const calls = SPLIT ? recs.map((rec) => [rec]) : [recs];
    for (const [at, call] of calls.entries()) {
      if (at > 0) await this.sequence(w);
      const { spent } = await this.deployment.run("push", async (ctx: MutationCtx) => {
        const base = new Base(ctx.db, SECRET);
        for (const rec of call) await this.#push(ctx, base, device, rec);
      });
      this.push.add(spent);
    }
    this.reclaimed += 1;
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
      const placed = await this.deployment.run("batch", async (ctx: MutationCtx) => {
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
        await new Place(ctx).batch(doc, waiting);
      });
      this.batches += 1;
      this.batch.add(placed.spent);
      await this.collect();
      if (Simulation.AUDIT) await this.#audit();
    }
    this.learn(w);
    await this.pins();
  }

  /** `EMBEDDED_NAMED_AUDIT=1`: check the head's tracks rows after every batch (`#audit`). */
  static readonly AUDIT = process.env.EMBEDDED_NAMED_AUDIT === "1";
  /** What the audit checked: dropped runs, those an entry names, and answers that parted. */
  readonly audited = { batches: 0, dropped: 0, named: 0, outside: 0, parted: 0, least: 0 };

  /**
   * The purge rule against the rows (docs/laws/retention.md): for every dropped run of the head,
   * whether any standing override names its ids, as the index of every writer's rows answers it, as
   * the rows of writers not loaded answer it (`Standing`, nothing loaded), and as the head's order
   * carries it (`Lane.indexed`); and the least floor each answers. Any that part is counted.
   */
  async #audit(): Promise<void> {
    await this.deployment.run("audit", async (ctx: MutationCtx) => {
      const doc = await ctx.db
        .query("heads")
        .withIndex("by_field", (q) => q.eq("field", FIELD))
        .unique();
      if (doc?.roots === undefined) throw new Error("no head");
      const roots = decodeRoots(Bytes.of(doc.roots));
      const rich = Texts.of(doc.kind) === "rich";
      const open = async (standing: Standing) => {
        const store = new Store(ctx.db, FIELD, "", doc.seq);
        const descent = await Branch.open(
          store,
          roots,
          { overrides: [], marks: [] },
          rich,
          new Ids(ctx.db, FIELD, doc.seq),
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
        return descent.text;
      };
      const writers = new Map<string, Writer>();
      for (const row of await ctx.db
        .query("tracks")
        .withIndex("by_field_and_seq", (q) => q.eq("field", FIELD))
        .collect())
        writers.set(row.writer, new Writer(Uint8Array.from(Buffer.from(row.writer, "hex"))));
      const every = new Standing(ctx.db, FIELD, doc.seq);
      const all = await open(every);
      await every.load(all, writers.values());
      const none = new Standing(ctx.db, FIELD, doc.seq);
      const ask = async <T>(question: () => T): Promise<T> => {
        for (;;)
          try {
            return question();
          } catch (error) {
            if (!(await none.fetch(error))) throw error;
          }
      };
      const [carried] = Lane.indexed(all.order);
      this.audited.batches += 1;
      for (const run of all.order.runs()) {
        if (run.dropped === undefined) continue;
        this.audited.dropped += 1;
        const loaded = all.overrides.names(run.first, run.len);
        const outside = await ask(() => none.names(run.first, run.len));
        const order = carried.names(run.first, run.len);
        if (loaded) this.audited.named += 1;
        if (outside) this.audited.outside += 1;
        if (loaded !== outside || loaded !== order) this.audited.parted += 1;
      }
      const least = await ask(() => none.least());
      if (least !== all.overrides.least() || least !== carried.least()) this.audited.least += 1;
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

  /** Device `w` applies every entry up to the head: its own placed, the others applied. */
  learn(w: number): void {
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

  /** The head's text and root, read whole. */
  async head(): Promise<{
    text: string;
    root: string;
    runs: number;
    items: number;
    visible: number;
    named: number;
  }> {
    const { result } = await this.deployment.run("head", async (ctx: MutationCtx) => {
      const doc = await ctx.db
        .query("heads")
        .withIndex("by_field", (q) => q.eq("field", FIELD))
        .unique();
      if (doc?.roots === undefined) throw new Error("no head");
      // The check reads the head whole: every order page too, top down.
      const store = new Store(ctx.db, FIELD, "", doc.seq);
      const roots = decodeRoots(Bytes.of(doc.roots));
      const standing = new Standing(ctx.db, FIELD, doc.seq);
      const { text } = await Branch.open(
        store,
        roots,
        { overrides: [], marks: [] },
        Texts.of(doc.kind) === "rich",
        new Ids(ctx.db, FIELD, doc.seq),
        standing,
      );
      await standing.load(
        text,
        this.devices.map((device) => device.writer),
      );
      const stack = Store.tops(roots).filter((key) => key.position.tree === "order");
      for (;;) {
        const key = stack.pop();
        if (key === undefined) break;
        const page = await store.fetch(key);
        text.load(page, key);
        stack.push(...Store.children(page));
      }
      const runs = text.order.runs();
      return {
        text: shown(text),
        root: Bytes.hex(text.root(new Hashes())),
        runs: runs.length,
        items: text.order.total,
        visible: text.order.visible,
        named: runs.filter((run) => run.named > 0).length,
      };
    });
    return result;
  }

  /**
   * G7: every node of every retained version and fold cursor readable, and the page rows held
   * exactly the distinct node versions they reach.
   */
  async retained(): Promise<{
    versions: number;
    cursors: number;
    reached: number;
    rows: number;
    unreadable: number;
    miscounted: number;
  }> {
    const { result } = await this.deployment.run("g7", async (ctx: MutationCtx) => {
      const reached = new Set<string>();
      let unreadable = 0;
      let miscounted = 0;
      const versions = await ctx.db
        .query("versions")
        .withIndex("by_field_and_seq", (q) => q.eq("field", FIELD))
        .collect();
      const cursors = await ctx.db
        .query("folds")
        .withIndex("by_field_and_writer", (q) => q.eq("field", FIELD))
        .collect();
      const texts = versions.flatMap((version) =>
        version.roots === undefined ? [] : [{ ...version, roots: version.roots }],
      );
      // Each version's own count of its stored pages, against the pages its roots reach.
      for (const version of texts) {
        const store = new Store(ctx.db, FIELD, "", version.seq);
        const mine = new Set<string>();
        const stack = Store.tops(decodeRoots(Bytes.of(version.roots)));
        for (;;) {
          const key = stack.pop();
          if (key === undefined) break;
          if (mine.has(key.key)) continue;
          if (key.position.tree !== "order") mine.add(key.key);
          try {
            stack.push(...Store.children(await store.fetch(key)));
          } catch {
            unreadable += 1;
          }
        }
        if (mine.size !== version.pages) miscounted += 1;
      }
      const roots = [
        ...texts.map((version) => ({
          store: new Store(ctx.db, FIELD, "", version.seq),
          roots: version.roots,
        })),
        ...cursors.map((cursor) => ({
          store: new Store(ctx.db, FIELD, cursor.space, FOLD + cursor.through, ""),
          roots: cursor.roots,
        })),
      ];
      for (const { store, roots: held } of roots) {
        const stack = Store.tops(decodeRoots(Bytes.of(held)));
        for (;;) {
          const key = stack.pop();
          if (key === undefined) break;
          if (reached.has(key.key)) continue;
          try {
            stack.push(...Store.children(await store.fetch(key)));
            reached.add(key.key);
          } catch {
            unreadable += 1;
          }
        }
      }
      const rows =
        this.deployment.tables.table("orderPages").docs.size +
        this.deployment.tables.table("viewPages").docs.size;
      return {
        versions: versions.length,
        cursors: cursors.length,
        reached: reached.size,
        rows,
        unreadable,
        miscounted,
      };
    });
    return result;
  }

  /**
   * G13 and G5: one writer types `online` records of the trace, pushed and placed as it goes, then
   * `records` more offline, pushed in calls of each of `calls`; every `every`-th offline record's
   * run from the first writes otherwise (a Head, and the cascade behind it). Every cut must queue the same bytes and
   * reach the same head as the uncut drain.
   */
  static async drain(
    path: string,
    online: number,
    records: number,
    every: number,
    calls: readonly number[],
  ): Promise<Record<string, unknown>[]> {
    const read = Simulation.#trace(path);
    const out: Record<string, unknown>[] = [];
    let uncut: { digest: string; root: string } | undefined;
    for (const call of [records, ...calls]) {
      const simulation = new Simulation(1, 1);
      await simulation.start();
      for (const txn of read.txns.slice(0, online)) await simulation.author(0, txn.patches);
      await simulation.drain();
      const device = simulation.devices[0] as Device;
      if (every > 0)
        for (let at = 0; at < records; at += every) simulation.otherwise.add(device.next + at);
      const placed = simulation.batch.documentsRead;
      const started = performance.now();
      const drained = await simulation.offline(0, read.txns.slice(online, online + records), call);
      const ms = performance.now() - started;
      const head = await simulation.head();
      const digest = simulation.digest.digest("hex");
      uncut ??= { digest, root: head.root };
      const reads = drained.calls.map((spent) => spent.documentsRead);
      const pages = drained.calls.map((spent) =>
        ["orderPages", "viewPages"].reduce(
          (sum, table) => sum + (spent.tables.get(table)?.docs ?? 0),
          0,
        ),
      );
      const g7 = await simulation.retained();
      out.push({
        trace: path,
        online,
        records: drained.records,
        call,
        calls: drained.calls.length,
        ...simulation.outcomes,
        applications: drained.applications,
        folded: drained.folded,
        callReads: {
          mean: +(reads.reduce((a, b) => a + b, 0) / reads.length).toFixed(1),
          max: Math.max(...reads),
        },
        callPages: {
          mean: +(pages.reduce((a, b) => a + b, 0) / pages.length).toFixed(1),
          max: Math.max(...pages),
        },
        foldReads: Math.max(0, ...drained.folds.map((spent) => spent.documentsRead)),
        total: [...drained.calls, ...drained.folds].reduce(
          (sum, spent) => sum + spent.documentsRead,
          simulation.batch.documentsRead - placed,
        ),
        foldWrites: {
          mean: +(
            drained.folds.reduce((sum, spent) => sum + spent.documentsWritten, 0) /
            Math.max(drained.folds.length, 1)
          ).toFixed(1),
          max: Math.max(0, ...drained.folds.map((spent) => spent.documentsWritten)),
        },
        cut: { digest: digest === uncut.digest, root: head.root === uncut.root },
        g7,
        ms: Math.round(ms),
      });
    }
    return out;
  }

  /**
   * A device that stood below the floor (docs/laws/retention.md): device 1 types `records` of the
   * trace offline on a seed, its pins released, while device 0 rewrites the whole text three times,
   * so the floor passes device 1's base and the tombstones it read are dropped and purged. Device 1
   * then pushes a call of `call` records at a time, each placed before the next, so its later
   * records fold records the floor has already passed. Every placement must hold, and device 0,
   * which learns every entry, must agree with the head.
   */
  static async below(
    path: string,
    records: number,
    call: number,
  ): Promise<Record<string, unknown>> {
    const read = Simulation.#trace(path);
    const simulation = new Simulation(2, 1);
    await simulation.start();
    await simulation.author(0, [[0, 0, "the seed text of a note. ".repeat(8)]]);
    await simulation.drain();
    const device = simulation.devices[1] as Device;
    const recs: Rec[] = [];
    for (const txn of read.txns.slice(0, records)) {
      const rec = Simulation.#record(device, txn.patches);
      if (rec === undefined) continue;
      device.take(rec);
      recs.push(rec);
    }
    simulation.away.add(1);
    await simulation.pins();
    const typist = simulation.devices[0] as Device;
    for (let at = 0; at < 3; at++) {
      const len = typist.overlay().order.visible;
      await simulation.author(0, [[0, len, String.fromCodePoint(0x61 + at).repeat(len + 1)]]);
      await simulation.sequence(0);
    }
    // Device 0 learns every entry, its own and device 1's Heads as the deployment wrote them.
    let thrown: string | undefined;
    for (let at = 0; at < recs.length && thrown === undefined; at += call) {
      await simulation.deployment.run("call", async (ctx: MutationCtx) => {
        const base = new Base(ctx.db, SECRET);
        for (const rec of recs.slice(at, at + call)) await simulation.#push(ctx, base, device, rec);
      });
      try {
        await simulation.sequence(0);
      } catch (error) {
        thrown = String(error).slice(0, 200);
      }
    }
    const head = await simulation.head();
    return {
      trace: path,
      records: recs.length,
      call,
      ...simulation.outcomes,
      thrown: thrown ?? null,
      agreed: shown(typist.text) === head.text,
    };
  }

  /**
   * A record whose `B` folds one standing on a floor below its own base (docs/laws/retention.md,
   * pins): device 0 authors z, then a while z is in flight (a's floor is z's base), pushes z and
   * learns it, authors b while a is in flight, then pushes a and learns it. Device 1 types between
   * each step, so every base differs, in the gap device 0 writes in, so where its records sit
   * depends on their frames, and the floor would pass z's base once a resolves. Every record must
   * merge: b's device's pin holds the field at a's floor, at which b's `B` places a.
   */
  static async transitive(): Promise<Record<string, unknown>> {
    const simulation = new Simulation(2, 1_000);
    await simulation.start();
    await simulation.author(1, [[0, 0, "the seed text of a note, long enough to edit. "]]);
    await simulation.sequence(1);
    const device = simulation.devices[0] as Device;
    const typist = simulation.devices[1] as Device;
    const type = async (count: number): Promise<void> => {
      for (let at = 0; at < count; at++) {
        await simulation.author(1, [[4, 0, String.fromCodePoint(0x41 + at)]]);
        await simulation.sequence(1);
      }
      simulation.learn(0);
      await simulation.pins();
    };
    const write = (text: string): Rec => {
      const rec = Simulation.#record(device, [[4, 0, text]]);
      if (rec === undefined) throw new Error("an empty record");
      device.take(rec);
      return rec;
    };
    const sent: string[] = [];
    const send = async (rec: Rec): Promise<void> => {
      const held = simulation.outcomes.merge;
      await simulation.deployment.run("push", async (ctx: MutationCtx) =>
        simulation.#push(ctx, new Base(ctx.db, SECRET), device, rec),
      );
      sent.push(simulation.outcomes.merge > held ? "merge" : "head");
      await simulation.sequence(0);
    };
    await type(2);
    const z = write("z");
    await type(2);
    const a = write("a");
    await send(z);
    await type(3);
    const b = write("b");
    await send(a);
    await type(3);
    const floor = await simulation.deployment.run("floor", async (ctx: MutationCtx) =>
      new Floors(ctx.db).of(FIELD),
    );
    await send(b);
    await type(1);
    simulation.learn(0);
    const head = await simulation.head();
    return {
      bases: [z.base, a.base, b.base],
      pins: [z.pin, a.pin, b.pin],
      floor: floor.result,
      sent,
      ...simulation.outcomes,
      agreed: [device, typist].every((held) => shown(held.text) === head.text),
    };
  }

  /**
   * A fold cursor replaced (docs/laws/fields.md): device 0 types `records` of the trace offline,
   * device 1 types between its two halves and device 0 learns that, so its second half stands on a
   * later base. Its first half is pushed a call of `call` at a time, its cursor written after each;
   * then the second half's cursor, at the later base, replaces it. The replacement writes rows,
   * never deletes the old cursor's pages, which the field's collection takes. Every page the
   * retained versions and cursor reach must read, the rows must be exactly those once collected,
   * and both devices must agree with the head.
   */
  static async replace(
    path: string,
    records: number,
    call: number,
  ): Promise<Record<string, unknown>> {
    const read = Simulation.#trace(path);
    const simulation = new Simulation(2, 1);
    await simulation.start();
    await simulation.author(1, [[0, 0, "the seed text of a note. ".repeat(8)]]);
    await simulation.drain();
    const device = simulation.devices[0] as Device;
    const typist = simulation.devices[1] as Device;
    const type = (txns: readonly Txn[]): Rec[] => {
      const out: Rec[] = [];
      for (const txn of txns) {
        const rec = Simulation.#record(device, txn.patches);
        if (rec === undefined) continue;
        device.take(rec);
        out.push(rec);
      }
      return out;
    };
    const half = Math.floor(records / 2);
    const first = type(read.txns.slice(0, half));
    for (let at = 0; at < 3; at++) {
      const len = typist.overlay().order.visible;
      await simulation.author(1, [[len, 0, String.fromCodePoint(0x61 + at)]]);
    }
    simulation.learn(0);
    const second = type(read.txns.slice(half, records));
    const fold = async (last: Rec) =>
      await simulation.deployment.run("fold", async (ctx: MutationCtx) =>
        Folds.write(ctx, FIELD, device.writer, last.base, last.since, last.counter),
      );
    const push = async (recs: readonly Rec[]) =>
      await simulation.deployment.run("call", async (ctx: MutationCtx) => {
        const base = new Base(ctx.db, SECRET);
        for (const rec of recs) await simulation.#push(ctx, base, device, rec);
      });
    for (let at = 0; at < first.length; at += call) {
      const slice = first.slice(at, at + call);
      await push(slice);
      await fold(slice.at(-1) as Rec);
    }
    const head = second.slice(0, call);
    await push(head);
    const replaced = await fold(head.at(-1) as Rec);
    const before = await simulation.retained();
    await simulation.collect();
    const after = await simulation.retained();
    await push(second.slice(call));
    await simulation.sequence(0);
    simulation.learn(1);
    const placed = await simulation.head();
    return {
      trace: path,
      records: first.length + second.length,
      call,
      bases: [(first[0] as Rec).base, (second[0] as Rec).base],
      ...simulation.outcomes,
      replaced: { written: replaced.spent.documentsWritten, read: replaced.spent.documentsRead },
      before,
      after,
      agreed: [device, typist].every((held) => shown(held.text) === placed.text),
    };
  }

  /**
   * A record whose `since` names records of its writer the field placed at or below its base, as a
   * record of another field still unresolved holds its replica's `since` back: device 0 inserts a
   * run and deletes it, each placed and learned, and device 1 types until the head has dropped and
   * purged the run. Device 0 then writes into the gap the run stood in, its `since` at the insert.
   * canonical(base) holds both records, so its `B` folds neither: the record must merge, place,
   * and every device agree with the head.
   */
  static async refold(): Promise<Record<string, unknown>> {
    const seed = "the seed text of a note, long enough to edit. ";
    const simulation = new Simulation(2, 1);
    await simulation.start();
    await simulation.author(1, [[0, 0, seed]]);
    const device = simulation.devices[0] as Device;
    simulation.learn(0);
    const since = device.next;
    await simulation.author(0, [[4, 0, "zzzz"]]);
    await simulation.author(0, [[4, 4, ""]]);
    let typed = 0;
    const purged = async (): Promise<boolean> =>
      (await simulation.head()).items === seed.length + typed;
    for (; typed < 64 && !(await purged());) {
      await simulation.author(1, [[30, 0, String.fromCodePoint(0x61 + (typed % 26))]]);
      typed += 1;
      simulation.learn(0);
      await simulation.pins();
    }
    const rec = Simulation.#record(device, [[4, 0, "y"]]);
    if (rec === undefined) throw new Error("an empty record");
    const held = simulation.outcomes.merge;
    let thrown: string | undefined;
    try {
      await simulation.deployment.run("push", async (ctx: MutationCtx) =>
        simulation.#push(ctx, new Base(ctx.db, SECRET), device, { ...rec, since }),
      );
      device.take(rec);
      await simulation.sequence(0);
    } catch (error) {
      thrown = String(error).slice(0, 200);
    }
    simulation.learn(1);
    const head = await simulation.head();
    return {
      typed,
      purged: head.items === seed.length + typed + 1,
      merged: simulation.outcomes.merge > held,
      thrown: thrown ?? null,
      agreed: simulation.devices.every((each) => shown(each.text) === head.text),
    };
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
   * The quadratics audit's fifth item, held: a device pins the floor at the text's start while
   * another pastes `size` characters, deletes every fourth, and types 40 keystrokes, each record
   * its own batch; answers the documents a keystroke's batch reads. A drop's walk enters only subtrees
   * holding a tombstone the floor lets it take, so a batch costs its path, whatever the deletions
   * the floor holds.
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

  /**
   * G8 (no placement stages): device 1 selects all of a text of `size` characters offline while
   * device 0 types `excluded` single characters inside it, each its own record and each between two
   * characters the selection holds; then device 1's delete is pushed and placed, its range
   * `excluded + 1` intervals at the head. Answers that one batch's cost against `LIMITS`.
   */
  static async select(size: number, excluded: number): Promise<Record<string, unknown>> {
    const simulation = new Simulation(2, 1);
    await simulation.start();
    await simulation.author(0, [[0, 0, "a".repeat(size)]]);
    await simulation.sequence(1);
    const selector = simulation.devices[1] as Device;
    const rec = Simulation.#record(selector, [[0, size, ""]]);
    if (rec === undefined) throw new Error("g8: nothing selected");
    selector.take(rec);
    await simulation.pins();
    const step = Math.floor(size / (excluded + 1));
    for (let at = excluded; at >= 1; at--) await simulation.author(0, [[at * step, 0, "x"]]);
    await simulation.deployment.run("push", async (ctx: MutationCtx) =>
      simulation.#push(ctx, new Base(ctx.db, SECRET), selector, rec),
    );
    const before = simulation.batch.documentsRead;
    const written = simulation.batch.documentsWritten;
    const queries = simulation.batch.databaseQueries;
    const started = performance.now();
    const batches = simulation.batches;
    await simulation.sequence(1);
    await simulation.drain();
    const head = await simulation.head();
    let converged = 0;
    for (const device of simulation.devices) if (shown(device.text) === head.text) converged += 1;
    return {
      size,
      excluded,
      outcome: simulation.outcomes,
      batches: simulation.batches - batches,
      read: simulation.batch.documentsRead - before,
      written: simulation.batch.documentsWritten - written,
      queries: simulation.batch.databaseQueries - queries,
      placed: head.text.length === excluded,
      refused: head.text.length === size + excluded,
      converged: `${converged}/2`,
      runs: head.runs,
      ms: Math.round(performance.now() - started),
    };
  }

  /**
   * A batch against `standing` overrides and marks: `standing` devices each delete the same
   * character from one base and hold their pins there, so each keeps an own-authored-delete mark
   * the floor never passes; then one record of another writer is pushed and placed, and what its
   * push and batch read of the tracks, the head and the versions counted, and the documents the
   * batch wrote. Each costs what it places, whatever stands.
   */
  static async tracks(standing: number): Promise<Record<string, unknown>> {
    const simulation = new Simulation(standing + 1, standing + 1);
    await simulation.start();
    await simulation.author(0, [[0, 0, "abcdefgh"]]);
    await simulation.sequence(0);
    for (const w of simulation.devices.keys()) simulation.learn(w);
    await simulation.pins();
    for (let w = 1; w <= standing; w++) await simulation.author(w, [[0, 1, ""]]);
    await simulation.sequence(0);
    const { result: held } = await simulation.deployment.run("held", async (ctx: MutationCtx) => {
      const doc = await ctx.db
        .query("heads")
        .withIndex("by_field", (q) => q.eq("field", FIELD))
        .unique();
      if (doc === null) throw new Error("no head");
      const rows = await ctx.db
        .query("tracks")
        .withIndex("by_field_and_seq", (q) => q.eq("field", FIELD))
        .collect();
      return {
        head: JSON.stringify(convexToJson(doc)).length,
        tracks: rows.reduce((sum, row) => sum + row.entry.byteLength, 0),
      };
    });
    const tracked = (spent: Spent) =>
      ["tracks", "heads", "versions"].reduce(
        (sum, table) => sum + (spent.tables.get(table)?.bytes ?? 0),
        0,
      );
    const batch = { bytes: tracked(simulation.batch), written: simulation.batch.documentsWritten };
    const frame = simulation.frame;
    const push = tracked(simulation.push);
    await simulation.author(0, [[4, 0, "x"]]);
    const pushed = tracked(simulation.push);
    await simulation.sequence(0);
    return {
      standing,
      tracks: held.tracks,
      head: held.head,
      frame: simulation.frame - frame,
      pushTracked: pushed - push,
      batchTracked: tracked(simulation.batch) - batch.bytes,
      batchWritten: simulation.batch.documentsWritten - batch.written,
    };
  }

  /**
   * G18 on the deployment (rich, `EMBEDDED_RICH`): one record types `size` characters, then each of
   * `marks` records marks a span of eight somewhere along it; answers the pages each mark's batch
   * reads, whatever the text's size.
   */
  static async richcost(size: number, marks: number): Promise<Record<string, unknown>> {
    const simulation = new Simulation(1, 1);
    await simulation.start();
    await simulation.author(0, [[0, 0, "a".repeat(size)]]);
    const device = simulation.devices[0] as Device;
    const pages: number[] = [];
    for (let at = 0; at < marks; at++) {
      const overlay = device.overlay();
      const from = Math.floor(((at * 7919) % 1000) * (size / 1000));
      const written: Value = {
        marks: [
          ...(Branch.marks(overlay) ?? []).map((mark) => ({
            from: mark.from,
            to: mark.to,
            key: mark.key,
            value: mark.value,
          })),
          { from, to: Math.min(size, from + 8), key: "b", value: at },
        ],
        text: overlay.render(),
      };
      const changes = Diff.richChanges(
        { text: overlay.render(), marks: Branch.marks(overlay) ?? [] },
        written,
      );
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
      const rec: Rec = {
        since: device.inflight[0]?.counter ?? device.next,
        counter: device.next++,
        base: device.known,
        pin: device.pin,
        clock,
        edits,
        written,
      };
      await simulation.deployment.run("push", async (ctx: MutationCtx) =>
        simulation.#push(ctx, new Base(ctx.db, SECRET), device, rec),
      );
      device.take(rec);
      const before = simulation.batch.tables.get("orderPages")?.docs ?? 0;
      const views = simulation.batch.tables.get("viewPages")?.docs ?? 0;
      await simulation.sequence(0);
      pages.push(
        (simulation.batch.tables.get("orderPages")?.docs ?? 0) -
          before +
          (simulation.batch.tables.get("viewPages")?.docs ?? 0) -
          views,
      );
    }
    const head = await simulation.head();
    return {
      size,
      marks,
      outcome: simulation.outcomes,
      pages: {
        mean: +(pages.reduce((a, b) => a + b, 0) / pages.length).toFixed(1),
        max: Math.max(...pages),
      },
      converged: shown(device.text) === head.text,
    };
  }

  static async replay(
    path: string,
    writers: number,
    k: number,
    limit = Number.POSITIVE_INFINITY,
    reclaim = 0,
  ): Promise<Record<string, unknown>> {
    const read = Simulation.#trace(path);
    const loaded = { txns: read.txns.slice(0, limit) };
    const simulation = new Simulation(writers, k);
    await simulation.start();
    const started = performance.now();
    // A pin held back for the whole run (`EMBEDDED_HOLD_PIN`): the last device types one record
    // and never sends it, so the field's floor stays at 0 while the others type.
    const held = process.env.EMBEDDED_HOLD_PIN === "1" && writers > 1;
    if (held) {
      const holder = simulation.devices[writers - 1] as Device;
      const rec = Simulation.#record(holder, [[0, 0, "h"]]);
      if (rec !== undefined) holder.take(rec);
      await simulation.pins();
    }
    for (let at = 0; at < loaded.txns.length; at++) {
      const txn = loaded.txns[at] as Txn;
      if (held && at % writers === writers - 1) continue;
      if (reclaim > 0 && at % reclaim === reclaim - 1) {
        await simulation.reclaim(at % writers, loaded.txns.slice(at, at + 5));
        at += 4;
      } else await simulation.author(at % writers, txn.patches);
    }
    await simulation.drain();
    const ms = performance.now() - started;
    const head = await simulation.head();
    const g7 = await simulation.retained();
    let converged = 0;
    for (const device of simulation.devices)
      if (
        shown(device.text) === head.text &&
        Bytes.hex(device.text.root(new Hashes())) === head.root
      )
        converged += 1;
    const per = (spent: Spent, count: number) => {
      const pages = ["orderPages", "viewPages"].map(
        (table) => spent.tables.get(table) ?? { docs: 0, bytes: 0 },
      );
      const pageDocs = pages.reduce((sum, held) => sum + held.docs, 0);
      const pageBytes = pages.reduce((sum, held) => sum + held.bytes, 0);
      const over = Math.max(count, 1);
      return {
        docs: +(spent.documentsRead / over).toFixed(1),
        queries: +(spent.databaseQueries / over).toFixed(1),
        kb: +(spent.bytesRead / 1024 / over).toFixed(1),
        pageDocs: +(pageDocs / over).toFixed(1),
        otherDocs: +((spent.documentsRead - pageDocs) / over).toFixed(2),
        otherKb: +((spent.bytesRead - pageBytes) / 1024 / over).toFixed(2),
        writes: +(spent.documentsWritten / over).toFixed(1),
      };
    };
    return {
      trace: path,
      ...(Simulation.AUDIT ? { audited: simulation.audited } : {}),
      writers,
      k,
      ...simulation.outcomes,
      converged: `${converged}/${writers}`,
      text: createHash("sha256").update(head.text).digest("hex").slice(0, 16),
      pushes: simulation.pushes,
      reclaimed: simulation.reclaimed,
      batches: simulation.batches,
      push: per(simulation.push, simulation.pushes),
      frameKb: +(simulation.frame / 1024 / Math.max(simulation.pushes, 1)).toFixed(1),
      batch: per(simulation.batch, simulation.batches),
      rows: simulation.deployment.tables.counts(),
      g7,
      order: { runs: head.runs, items: head.items, visible: head.visible, named: head.named },
      ms,
    };
  }
}
