/**
 * One history run against the deployment's real chunked field (`src/component/chunked`: the
 * check, the push's `Head` over its stale snapshot and `further`, the log, the fold, the hosted
 * write) over a versioned in-memory store, the steps a push and a settle take as `server/heads.ts`
 * and `component/chunks.ts` take them. A device is the engine's TypeScript port authoring its
 * records over its own view (the head at the version it last synced, adopted, with its own
 * unfolded records applied pending), as `walker checkread` authors them; the device's Rust held
 * state is not in this process.
 *
 * After every step the reads are held to the {@link Model}: a device's own view after each of its
 * writes, offline included (its last synced state and its unsent writes); the row after every
 * settle, and the head's render beside it; a device's view after a sync at a settled version.
 * At the end every device comes online and pushes, the field settles and each device syncs: no
 * write lost, each in the final state or refused with a typed code, and no
 * `EMBEDDED_INVARIANT` at any step.
 */
import type { Value } from "convex/values";

import { Addressed } from "../../src/component/chunked/addressed";
import { Check } from "../../src/component/chunked/check";
import { Field, PENDING } from "../../src/component/chunked/field";
import { Folding } from "../../src/component/chunked/fold";
import { FurtherReads } from "../../src/component/chunked/further";
import { Head } from "../../src/component/chunked/head";
import { Hosting } from "../../src/component/chunked/hosted";
import { Log } from "../../src/component/chunked/log";
import { ConvexReads } from "../../src/component/chunked/reads";
import { Records, writerTie } from "../../src/component/chunked/records";
import { ConvexStore } from "../../src/component/chunked/store";
import { type Version, digest } from "../../src/component/chunked/version";
import { Author } from "../../src/sequence/chunk/key";
import type { Edited } from "../../src/sequence/chunk/fold";
import type { Kind as Shape } from "../../src/sequence/schema";
import type { History, Step } from "./history";
import { Histories } from "./history";
import { type Intent, type Kind, Model, type Observed } from "./model";
import { type Ctx, Versions } from "./store";
import { Tokens } from "./values";

const FIELD = "oracle:field";
const PLACE = { table: "notes", rowId: "notes:1", name: "body" };
const STARTER = "5e".repeat(16);
const SHAPES: Record<Kind, Shape> = {
  text: { kind: "text" },
  list: { kind: "list", item: { kind: "map", fields: [] } },
  tree: { kind: "tree", item: { kind: "map", fields: [] } },
  map: { kind: "map", fields: [] },
};

interface Row {
  readonly value: Value;
  readonly entry?: Version;
}

interface Kept {
  readonly counter: number;
  readonly intent: Intent;
  ops: Edited[];
  readonly refused: boolean;
  /** The version whose commit logged it. */
  logged?: number;
  /** A refusal's code, typed or not. */
  code?: string;
  /** Refused by the fold after it logged, a marker naming it (docs/spec/fields/merge.yaml, Row),
   * or by the device keying it again. */
  flipped?: true;
  /** The digest of the row value it was keyed on while the field was unstarted: its push waits
   * for the chunk answer while the row holds another (docs/spec/fields/log.yaml, Unlanded). */
  seeded?: string;
}

/** A write the deployment ran itself, its row flipped by a fold (a hosted run's). */
interface Hosted {
  flipped?: string;
}

/** One change to the model, in commit order: `owner` refused later drops it on a rebuild. */
interface Entry {
  readonly at: number;
  readonly change: (model: Model) => void;
  readonly owner?: Kept | Hosted;
}

interface Device {
  readonly writer: string;
  /** The version its view stands on. */
  at: number;
  online: boolean;
  counter: number;
  /** The clock its writes mint from, kept across its records as the device's containers keep
   * theirs (`crates/storage/src/held/containers/read.rs`, `edits`). */
  readonly offs: { next: number };
  /** The newest version a push of its answered: a check older than it is not trusted. */
  answered: number;
  readonly records: Kept[];
}

export interface Failure {
  /** The step it failed at, the end's steps past the history's. */
  readonly step: number;
  readonly check: "read" | "lost" | "invariant" | "threw" | "refused";
  readonly message: string;
}

export interface Ran {
  readonly failure?: Failure;
  readonly steps: number;
  readonly commits: number;
  readonly documents: number;
}

const buffer = (bytes: Uint8Array): ArrayBuffer => new Uint8Array(bytes).buffer;

const queried = (ctx: Ctx): ConvexReads => Reflect.construct(ConvexReads, [ctx]);
const written = (ctx: Ctx): ConvexStore => Reflect.construct(ConvexStore, [ctx]);

const message = (error: unknown): string =>
  error instanceof Error ? `${error.name}: ${error.message}` : JSON.stringify(error);

const invariant = (error: unknown): boolean => {
  const data: unknown =
    typeof error === "object" && error !== null ? Reflect.get(error, "data") : undefined;
  const text = `${message(error)} ${JSON.stringify(data ?? null)}`;
  return text.includes("INVARIANT") || text.includes("Invariant");
};

class Stop {
  constructor(readonly failure: Failure) {}
}

export class System {
  readonly #store = new Versions();
  readonly #tokens = new Tokens();
  readonly #rows: Row[] = [];
  readonly #models: Model[] = [];
  /** Each version: no logged row unfolded at it. */
  readonly #settled: boolean[] = [];
  readonly #devices: Device[];
  readonly #shape: Shape;
  #model: Model;
  #seeded: Observed | undefined;
  readonly #journal: Entry[] = [];
  #entries: Omit<Entry, "at">[] = [];
  readonly #markers = new Set<string>();
  #step = 0;
  /** Each hosted row the history logged, by its id: what a flip of it names. */
  readonly #hostings = new Map<string, Hosted>();
  /** The version the field started at: no snapshot a step reads is older (a stale snapshot is a
   * recent one, and a field is started long before the writes a history draws). */
  #born = 0;
  #log: string[] | undefined;

  constructor(
    private readonly history: History,
    log = false,
  ) {
    this.#shape = SHAPES[history.kind];
    this.#model = new Model(history.kind);
    this.#devices = Array.from({ length: history.devices }, (_, at) => ({
      writer: `d${at + 1}`.repeat(16),
      at: 0,
      online: true,
      counter: 0,
      offs: { next: 0 },
      answered: 0,
      records: [],
    }));
    if (log) this.#log = [];
  }

  get lines(): readonly string[] {
    return this.#log ?? [];
  }

  #say(line: string): void {
    this.#log?.push(`  [${this.#step}] ${line}`);
  }

  get #row(): Row {
    const row = this.#rows[this.#rows.length - 1];
    if (row === undefined) throw new Stop({ step: this.#step, check: "threw", message: "no row" });
    return row;
  }

  #commit(row: Row, settled: boolean): void {
    const at = this.#rows.length;
    for (const entry of this.#entries) this.#journal.push({ ...entry, at });
    this.#entries = [];
    this.#rows.push(row);
    this.#models.push(this.#model.copy());
    this.#settled.push(settled);
  }

  /** A change to the model, journaled with the commit it lands in. */
  #change(change: (model: Model) => void, owner?: Kept | Hosted): void {
    change(this.#model);
    this.#entries.push({ change, ...(owner === undefined ? {} : { owner }) });
  }

  /** The model from scratch, without the writes a fold refused after they committed. */
  #rebuild(): void {
    const model = new Model(this.history.kind);
    if (this.#seeded !== undefined) model.seed(this.#seeded);
    const live = (entry: Omit<Entry, "at">): boolean =>
      entry.owner === undefined ||
      ("counter" in entry.owner ? entry.owner.flipped !== true : entry.owner.flipped === undefined);
    let next = 0;
    for (let at = 0; at < this.#rows.length; at += 1) {
      for (; next < this.#journal.length && this.#journal[next]?.at === at; next += 1) {
        const entry = this.#journal[next];
        if (entry !== undefined && live(entry)) entry.change(model);
      }
      this.#models[at] = model.copy();
    }
    for (const entry of this.#entries) if (live(entry)) entry.change(model);
    this.#model = model;
  }

  #fail(check: Failure["check"], text: string): never {
    throw new Stop({ step: this.#step, check, message: text });
  }

  #hold(where: string, value: Value | undefined, model: Model = this.#model): void {
    const differs = model.differs(Tokens.observe(this.history.kind, value));
    if (differs !== undefined && process.env.ORACLE_DEBUG !== undefined)
      this.#say(`debug ${where}: ${JSON.stringify(value)}`);
    if (differs !== undefined) this.#fail("read", `${where}: ${differs}`);
  }

  async run(): Promise<Ran> {
    try {
      await this.#start();
      for (const [at, step] of this.history.steps.entries()) {
        this.#step = at;
        this.#say(Histories.line(step));
        await this.#guard(() => this.#take(step));
      }
      this.#step = this.history.steps.length;
      await this.#guard(() => this.#end());
      return this.#ran();
    } catch (error) {
      if (error instanceof Stop) return this.#ran(error.failure);
      throw error;
    }
  }

  #ran(failure?: Failure): Ran {
    return {
      ...(failure === undefined ? {} : { failure }),
      steps: this.history.steps.length,
      commits: this.#store.now,
      documents: ["chunkBodies", "chunkHeads", "chunkRows"].reduce(
        (sum, table) => sum + this.#store.count(table),
        0,
      ),
    };
  }

  async #guard(body: () => Promise<void>): Promise<void> {
    try {
      await body();
    } catch (error) {
      if (error instanceof Stop) throw error;
      if (process.env.ORACLE_DEBUG !== undefined && error instanceof Error)
        this.#say(`debug stack: ${error.stack ?? ""}`);
      this.#fail(invariant(error) ? "invariant" : "threw", message(error));
    }
  }

  async #start(): Promise<void> {
    const seed = this.#tokens.seed(this.history.kind, this.history.size);
    const shown = await this.#store.read(0, async (ctx) => {
      const opened = await this.#open(ctx, seed);
      await opened.all();
      return await opened.render();
    });
    this.#seeded = Tokens.observe(this.history.kind, shown);
    this.#model.seed(this.#seeded);
    this.#commit({ value: seed }, true);
    if (this.history.unstarted) return;
    await this.#store.write(async (ctx) => {
      await new Log(written(ctx)).write({
        writer: STARTER,
        rows: [
          { field: FIELD, records: buffer(new Records([]).encode(STARTER)), last: 0, wake: "w" },
        ],
        forget: [],
      });
    });
    this.#commit({ value: seed }, false);
    const folded = await this.#store.write(
      async (ctx) =>
        await new Folding(written(ctx)).run({
          field: FIELD,
          ...PLACE,
          kind: this.#shape,
          value: seed,
          rest: 0,
        }),
    );
    const row: Row =
      folded.kind === "folded" ? { value: folded.value, entry: folded.version } : { value: seed };
    this.#commit(row, false);
    // The starter's row holds no record, so no fold passes it: it stands for a start before the
    // history, and goes with it.
    await this.#store.write(async (ctx) => {
      for (const logged of await ctx.db.query("chunkRows").collect())
        if (logged.writer === STARTER) await ctx.db.delete("chunkRows", logged._id);
    });
    this.#commit(row, true);
    this.#born = this.#store.now;
    for (const device of this.#devices) device.at = this.#store.now;
  }

  /** The field as a reader at `ctx`'s version holds it, `value` adopted; or the first state an
   * unstarted one stands at, seeded from `value` and finished under the bound as `Head.open`
   * finishes it, the state a device seeding it keys against (docs/spec/fields/merge.yaml, Born). */
  async #open(ctx: Ctx, value: Value): Promise<Field> {
    const reads = queried(ctx);
    const stored = await Field.open(reads, FIELD, this.#shape);
    const field = stored ?? Field.seeded(reads, { field: FIELD, ...PLACE }, this.#shape, value);
    if ((await field.adopted(value)).length > 0 && stored === undefined)
      await field.finish(field.control.version.counter + 1);
    return field;
  }

  async #take(step: Step): Promise<void> {
    switch (step.t) {
      case "write":
        return await this.#write(step.d, step.pick, step.at, false);
      case "refuse": {
        const device = this.#devices[step.d];
        if (device === undefined || !device.online) return;
        await this.#write(step.d, step.pick, step.at, true);
        return await this.#push(step.d, 0);
      }
      case "push":
        return await this.#push(step.d, step.stale);
      case "hosted":
        return await this.#hosted(step.pick, step.at, step.stale);
      case "plain":
        return await this.#plain(step.pick, step.at);
      case "settle":
        return await this.#settle();
      case "sync":
        return await this.#sync(step.d);
      case "offline":
      case "online": {
        const device = this.#devices[step.d];
        if (device !== undefined) device.online = step.t === "online";
        return;
      }
    }
  }

  async #end(): Promise<void> {
    this.#say("end: every device online, pushed, settled, synced");
    for (const [at, device] of this.#devices.entries()) {
      device.online = true;
      await this.#push(at, 0);
    }
    await this.#settle();
    for (const at of this.#devices.keys()) await this.#sync(at);
    for (const device of this.#devices)
      for (const record of device.records) {
        if (record.code === undefined) continue;
        if (record.code.includes("INVARIANT"))
          this.#fail(
            "invariant",
            `record ${device.writer.slice(0, 2)}#${record.counter} refused ${record.code}`,
          );
        if (!record.refused && record.flipped !== true)
          this.#fail(
            "refused",
            `record ${device.writer.slice(0, 2)}#${record.counter} refused ${record.code}, which the model applies`,
          );
      }
    const row = this.#row.value;
    const differs = this.#model.differs(Tokens.observe(this.history.kind, row));
    if (differs !== undefined) this.#fail("lost", `final row: ${differs}`);
  }

  /** Records of `device` its view at `version` holds pending: not refused, and unfolded there. */
  #pending(device: Device, version: number): Kept[] {
    return device.records.filter(
      (record) =>
        !record.refused &&
        record.code === undefined &&
        (record.logged === undefined ||
          !this.#settled.some(
            (settled, at) => settled && at > (record.logged ?? 0) && at <= version,
          )),
    );
  }

  /** The model's view for `device`: the model at its version, with its records there unlanded. */
  #view(device: Device): Model {
    const model = (this.#models[device.at] ?? this.#model).copy();
    for (const record of this.#pending(device, device.at))
      if (record.logged === undefined || record.logged > device.at) model.apply(record.intent);
    return model;
  }

  /** The index the field's dictionary gives `writer` at `ctx`'s version, or {@link PENDING}: what a
   * view applies its own records under, as `Head.open` applies a writer's own rows. */
  static async #own(ctx: Ctx, writer: string): Promise<number> {
    return (await queried(ctx).name(FIELD, writer))?.index ?? PENDING;
  }

  async #write(d: number, pick: number, at: number, refused: boolean): Promise<void> {
    const device = this.#devices[d];
    if (device === undefined) return;
    const tie = writerTie(device.writer);
    const value = this.#rows[device.at]?.value ?? null;
    const pending = this.#pending(device, device.at);
    const model = this.#view(device);
    const { record, shown } = await this.#store.read(device.at, async (ctx) => {
      const unstarted = (await Field.open(queried(ctx), FIELD, this.#shape)) === undefined;
      const opened = await this.#open(ctx, value);
      const own = await System.#own(ctx, device.writer);
      for (const held of pending)
        await opened.apply(held.ops, own, await opened.judge(held.ops, own));
      await opened.all();
      const view = await opened.render();
      const { next, intent } = this.#tokens.write(this.history.kind, view, pick, at);
      const minted = Field.spell(opened.diff(next, Author.device(own), tie, device.offs), own);
      const ops = Addressed.decode(Addressed.encode(minted, tie), tie);
      await opened.apply(ops, own, await opened.judge(ops, own));
      return {
        record: {
          counter: device.counter + 1,
          intent: model.ids(intent),
          ops,
          refused,
          ...(unstarted ? { seeded: digest(value) } : {}),
        },
        shown: await opened.render(),
      };
    });
    if (!refused) device.counter += 1;
    device.records.push(record);
    this.#say(`d${d + 1} #${record.counter} ${JSON.stringify(record.intent)}`);
    if (this.#settled[device.at] === true) {
      if (!refused) model.apply(record.intent);
      if (!refused) this.#hold(`d${d + 1}'s own view after its write`, shown, model);
    }
  }

  async #push(d: number, stale: number): Promise<void> {
    const device = this.#devices[d];
    if (device === undefined || !device.online) return;
    const waiting = device.records.some(
      (record) =>
        record.logged === undefined &&
        record.code === undefined &&
        record.seeded !== undefined &&
        record.seeded !== digest(this.#row.value),
    );
    if (waiting) await this.#rekey(d, this.#store.now);
    const sending = device.records.filter(
      (record) => record.logged === undefined && record.code === undefined,
    );
    if (sending.length === 0) return;
    const tie = writerTie(device.writer);
    const ops = sending.map((record) => buffer(Addressed.encode(record.ops, tie)));
    let checked = Math.max(this.#born, this.#store.now - stale);
    if (checked < device.answered) checked = this.#store.now;
    const read = async (version: number) => {
      const value = this.#rows[version]?.value ?? null;
      const snap = await this.#store.read(
        version,
        async (ctx) =>
          await new Check(queried(ctx)).read({
            field: FIELD,
            kind: this.#shape,
            writer: device.writer,
            digest: digest(value),
            ops,
            whole: false,
          }),
      );
      return { value, snap };
    };
    let view = await read(checked);
    if (view.snap.behind === true && checked !== this.#store.now) {
      checked = this.#store.now;
      view = await read(checked);
    }
    const asked = {
      field: FIELD,
      kind: this.#shape,
      writer: device.writer,
      digest: digest(view.value),
      ops,
    };
    const further = {
      bodies: async (named: string, incs: readonly number[], version: Version) =>
        await this.#store.read(
          checked,
          async (ctx) => await new FurtherReads(queried(ctx)).bodies(named, [...incs], version),
        ),
    };
    const before = this.#row;
    const landed = await this.#store.write(async (ctx) => {
      const head = await Head.open(view.snap, asked, this.#shape, view.value, further);
      const logged = [];
      let value: Value = view.value;
      const applied: Kept[] = [];
      for (const record of sending) {
        if (record.refused) {
          record.code = "EMBEDDED_REJECTED";
          continue;
        }
        const verdict = await head.verdict(record.counter, record.ops, (expected) => {
          value = expected;
          return expected;
        });
        if (verdict.kind === "refused") {
          record.code = verdict.code;
          if (process.env.ORACLE_DEBUG !== undefined) {
            const probe = await Head.open(view.snap, asked, this.#shape, view.value, further);
            this.#say(`debug refusal: ${probe.reason(await probe.admit(record.ops))}`);
          }
          continue;
        }
        logged.push(verdict.logged);
        applied.push(record);
      }
      const last = logged[logged.length - 1];
      if (last !== undefined)
        await new Log(written(ctx)).write({
          writer: device.writer,
          rows: [
            {
              field: FIELD,
              records: buffer(new Records(logged).encode(device.writer)),
              last: last.counter,
              wake: "w",
              ...(view.snap.heads.length > 0 ? {} : { seed: digest(view.value) }),
            },
          ],
          forget: [],
          deployed: head.counter,
        });
      return { applied, value, logged: last !== undefined };
    });
    for (const record of landed.applied) {
      record.logged = this.#store.now;
      this.#change((model) => model.apply(record.intent), record);
    }
    device.answered = this.#store.now;
    this.#commit(before, !landed.logged && this.#settled[this.#settled.length - 1] === true);
    this.#say(
      `d${d + 1} pushed ${sending.length} (checked at v${checked} of v${this.#store.now - 1}): ${sending.map((record) => record.code ?? "logged").join(", ")}`,
    );
  }

  async #hosted(pick: number, at: number, stale: number): Promise<void> {
    this.#change((model) => model.adopt());
    const before = this.#row;
    const view = await this.#store.read(this.#store.now, async (ctx) => {
      if ((await Field.open(queried(ctx), FIELD, this.#shape)) === undefined) return before.value;
      const opened = await this.#open(ctx, before.value);
      await opened.all();
      return await opened.render();
    });
    const { next, intent } = this.#tokens.write(this.history.kind, view, pick, at);
    const version = Math.max(this.#born, this.#store.now - stale);
    const snap = await this.#store.read(
      version,
      async (ctx) => await Hosting.read(queried(ctx), FIELD, this.#shape, before.value),
    );
    const logged = await this.#store.write(async (ctx) => {
      return await new Hosting(written(ctx)).write(
        {
          field: FIELD,
          ...PLACE,
          kind: this.#shape,
          value: before.value,
          ...(before.entry === undefined ? {} : { entry: before.entry }),
          written: next,
        },
        snap,
      );
    });
    const resolved = this.#model.ids(intent);
    const owner: Hosted = {};
    if (logged !== null) this.#hostings.set(String(logged), owner);
    this.#change((model) => model.apply(resolved), owner);
    this.#commit(
      logged === null ? { ...before, value: next } : before,
      logged === null && this.#settled[this.#settled.length - 1] === true,
    );
    this.#say(`hosted ${JSON.stringify(intent)} (read at v${version})`);
  }

  async #plain(pick: number, at: number): Promise<void> {
    const before = this.#row;
    const unstarted = await this.#store.read(
      this.#store.now,
      async (ctx) => (await Field.open(queried(ctx), FIELD, this.#shape)) === undefined,
    );
    if (!unstarted && !Tokens.identified(this.history.kind, before.value)) return;
    const { next, intent } = this.#tokens.write(this.history.kind, before.value, pick, at);
    if (unstarted) {
      const shown = Tokens.observe(this.history.kind, next);
      this.#change((model) => {
        model.apply(intent);
        model.base(shown);
      });
    } else if (this.history.kind === "text" && typeof next === "string") {
      const fresh = intent.op === "insert" ? intent.tokens : [];
      this.#change((model) => model.plain(next, fresh));
    } else this.#change((model) => model.apply(intent));
    await this.#store.write(async () => undefined);
    this.#commit(
      { ...before, value: next },
      unstarted && this.#settled[this.#settled.length - 1] === true,
    );
    this.#say(`plain ${JSON.stringify(intent)}`);
  }

  async #settle(): Promise<void> {
    this.#change((model) => model.adopt());
    let folds = 0;
    if (process.env.ORACLE_DEBUG !== undefined)
      await this.#store.read(this.#store.now, async (ctx) => {
        const rows = await ctx.db.query("chunkRows").collect();
        const heads = await ctx.db.query("chunkHeads").collect();
        this.#say(
          `debug rows ${JSON.stringify(rows.map((row) => ({ ts: String(row.ts), seq: row.seq, field: row.field, writer: String(row.writer).slice(0, 4) })))} heads ${JSON.stringify(
            heads.map((head) => ({ cursor: head.cursor, field: head.field })),
            (_, v: unknown) => (typeof v === "bigint" ? String(v) : v),
          )} snapshot ${String(Reflect.get(Object(ctx.meta), "getSnapshotTs")?.call(ctx.meta))}`,
        );
      });
    for (;;) {
      const before = this.#row;
      const said: unknown[][] = [];
      const log = console.log;
      // A fold names a hosted row it flips only in the deployment's log (`fold.ts`, `#mark`).
      console.log = (...args: unknown[]) => void said.push(args);
      const answer = await this.#store
        .write(
          async (ctx) =>
            await new Folding(written(ctx)).run({
              field: FIELD,
              ...PLACE,
              kind: this.#shape,
              value: before.value,
              rest: 0,
              ...(before.entry === undefined ? {} : { entry: before.entry }),
            }),
        )
        .finally(() => {
          console.log = log;
        });
      for (const args of said)
        if (args[0] === "embedded-flipped") this.#say(`hosted row flipped: ${String(args[2])}`);
      folds += 1;
      this.#say(
        answer.kind === "folded"
          ? `fold: ${answer.records} record(s), shown ${answer.shown}, more ${answer.more}`
          : `fold: ${answer.kind}`,
      );
      const done = answer.kind === "idle" || !answer.more || folds >= 64;
      const row =
        answer.kind === "folded" && answer.shown
          ? { value: answer.value, entry: answer.version }
          : before;
      this.#commit(row, done);
      if (done) break;
    }
    this.#say(`settled in ${folds} fold(s)`);
    await this.#flips();
    this.#hold("the row after a settle", this.#row.value);
    const shown = Tokens.observe(this.history.kind, this.#row.value);
    this.#change((model) => model.base(shown));
    const value = this.#row.value;
    const rendered = await this.#store.read(this.#store.now, async (ctx) => {
      const opened = await this.#open(ctx, value);
      await opened.all();
      return await opened.render();
    });
    this.#hold("the head's render after a settle", rendered);
  }

  /** Every record a fold flipped since the last look (`chunkMarkers`): refused after it logged,
   * archived on its device as a `rejected` revision with the marker's code; an invariant's code is
   * check 3's failure. The model forgets each and is rebuilt. */
  async #flips(): Promise<void> {
    const markers = await this.#store.read(
      this.#store.now,
      async (ctx) => await ctx.db.query("chunkMarkers").collect(),
    );
    let moved = false;
    for (const marker of markers) {
      if (this.#markers.has(marker._id)) continue;
      this.#markers.add(marker._id);
      const device = this.#devices.find((each) => each.writer === marker.writer);
      const flipped: unknown = marker.flipped;
      if (device === undefined || !Array.isArray(flipped)) continue;
      for (const each of flipped) {
        const counter: unknown = Reflect.get(Object(each), "counter");
        const code: unknown = Reflect.get(Object(each), "code");
        const record = device.records.find(
          (held) =>
            held.counter === counter && held.logged !== undefined && held.code === undefined,
        );
        if (record === undefined) continue;
        record.code = typeof code === "string" ? code : JSON.stringify(code);
        record.flipped = true;
        moved = true;
        this.#say(`fold flipped ${device.writer.slice(0, 2)}#${record.counter}: ${record.code}`);
        if (record.code.includes("INVARIANT"))
          this.#fail(
            "invariant",
            `the fold flipped ${device.writer.slice(0, 2)}#${record.counter} ${record.code}`,
          );
      }
    }
    if (moved) this.#rebuild();
  }

  async #sync(d: number): Promise<void> {
    const device = this.#devices[d];
    if (device === undefined || !device.online) return;
    device.at = this.#settled.lastIndexOf(true);
    const shown = await this.#rekey(d, device.at);
    this.#hold(`d${d + 1}'s view after a sync`, shown, this.#view(device));
  }

  /** Every unsent record of device `d` keyed again from its intent over the field at `version`,
   * its own logged records applied first, as a device keys its unsent writes on a state it landed
   * (docs/spec/fields/log.yaml, Unlanded); the view they leave. */
  async #rekey(d: number, version: number): Promise<Value> {
    const device = this.#devices[d];
    if (device === undefined) return null;
    const value = this.#rows[version]?.value ?? null;
    const pending = this.#pending(device, version);
    const tie = writerTie(device.writer);
    return await this.#store.read(version, async (ctx) => {
      const unstarted = (await Field.open(queried(ctx), FIELD, this.#shape)) === undefined;
      const opened = await this.#open(ctx, value);
      const own = await System.#own(ctx, device.writer);
      for (const held of pending) {
        if (held.logged !== undefined) {
          await opened.apply(held.ops, own, await opened.judge(held.ops, own));
          continue;
        }
        await opened.all();
        const next = Tokens.apply(this.history.kind, await opened.render(), held.intent);
        if (next === undefined) {
          held.code = "EMBEDDED_REJECTED";
          held.flipped = true;
          this.#say(`d${d + 1} #${held.counter} keyed again: refused, its parent gone`);
          continue;
        }
        const minted = Field.spell(opened.diff(next, Author.device(own), tie, device.offs), own);
        held.ops = Addressed.decode(Addressed.encode(minted, tie), tie);
        if (unstarted) held.seeded = digest(value);
        else delete held.seeded;
        await opened.apply(held.ops, own, await opened.judge(held.ops, own));
      }
      await opened.all();
      return await opened.render();
    });
  }
}
