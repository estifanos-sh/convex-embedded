/**
 * One history run against the deployment's real chunked field over a versioned in-memory store: a
 * push is the application's runs over the row as `server/carry.ts` carries them to their one
 * `fields.push` (`component/chunked/heads.ts`: each record prepared on its stale `S`, its declared
 * argument held to `render(S + ops)`, its replayed handler's write judged and corrected where it is
 * not what the ops render, the receipts, the hold and the component's log), each fold it answers
 * written into the row; a server mutation's write is the component's `chunks.hosted` over its stale
 * `hostedState`, and a settle the fold, each through the {@link Deployment}'s handlers as Convex
 * runs them. A device is the engine's TypeScript port authoring its records over its own view (the
 * head at the version it last synced, adopted, with its own unfolded records applied pending), a
 * further read past its check's answering every chunk asked at the control's version
 * ({@link Deployment}); the device's Rust held state is not in this process.
 *
 * After every step the reads are held to the {@link Model}: a device's own view after each of its
 * writes, offline included (its last synced state and its unsent writes); the row after every
 * settle, and the head's render beside it; a device's view after a sync at a settled version.
 * Each record declares the field as its device's view renders it, and runs again once on
 * `render(S + ops)` where that is not it (docs/spec/fields/log.yaml, Prepared).
 * At the end every device comes online and pushes, the field settles and each device syncs: no
 * write lost, each in the final state or refused with a typed code, and no
 * `EMBEDDED_INVARIANT` at any step.
 */
import type { Value } from "convex/values";

import type { Owner } from "../../../../docs/spec/fields/ids.yaml";
import type { Indexed, Placed } from "../../../../docs/spec/sync/peers.yaml";
import type { Settled } from "../../../../docs/spec/fields/log.yaml";

import { Addressed } from "../../src/component/chunked/addressed";
import { Field, PENDING } from "../../src/component/chunked/field";
import { type Answer, Folder } from "../../src/component/chunked/fold";
import { Log } from "../../src/component/chunked/log";
import { ConvexReads } from "../../src/component/chunked/reads";
import { Answers } from "../../src/component/chunked/answer";
import { sameBytes } from "../../src/component/sequenced/bytes";
import { Records, writerTie } from "../../src/component/chunked/records";
import { ConvexStore } from "../../src/component/chunked/store";
import {
  type Pair,
  UNFOLDED,
  type Version,
  digest,
  unseeded,
} from "../../src/component/chunked/version";
import { Lines } from "../../src/component/sequenced/lines";
import { type Past, pastOrder } from "../../src/component/sequenced/log";
import { Receipts } from "../../src/component/sequenced/receipts";
import { Author } from "../../src/sequence/chunk/author";
import type { Edited } from "../../src/sequence/chunk/fold";
import { Row as Chunk } from "../../src/sequence/chunk/op";
import type { Tie } from "../../src/sequence/chunk/tie";
import type { Kind as Shape } from "../../src/sequence/schema";
import type { HeldField } from "../../src/server/batch";
import { EntropyStream, withEntropy } from "../../src/lib/entropy";
import type { Left } from "../../src/component/chunked/heads";
import { Paged } from "../../src/server/paged";
import { Push } from "../../src/component/chunked/push";
import { Unpushed } from "../../src/component/chunked/unpushed";
import { Carried as Carry } from "./carried";
import { entryOf } from "../../src/server/settles";
import { Host } from "../../src/component/chunked/hosted";
import { Lineage } from "../../src/component/sequenced/lineage";
import { Ancestry } from "../../src/component/sequenced/ancestry";
import { Stamp } from "../../src/component/stamp";
import { Hex } from "../../src/lib/digest";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Writer } from "../../src/sequence/writer";
import { Costs } from "./costs";
import { Deployment } from "./deployment";
import { Registry } from "./registry";
import type { Handler, History, Step } from "./history";
import { Histories, decodeHandler } from "./history";
import { type Intent, type Kind, Model, type Observed } from "./model";
import { type Ctx, type Doc, Versions } from "./store";
import { Tokens } from "./values";

const PLACE = { table: "notes", rowId: "notes:1", name: "body" };
/** The field as a device names it (`Lineage.ref`), which a push derives for a row it writes. */
const FIELD = Lineage.ref(PLACE.table, PLACE.rowId, PLACE.name);
const STARTER = `03${"5e".repeat(16)}`;
const EPOCH = 1_700_000_000_000;
const SHAPES: Record<Kind, Shape> = {
  text: { kind: "text" },
  list: { kind: "list", item: { kind: "map", fields: [] } },
  tree: { kind: "tree", item: { kind: "map", fields: [] } },
  map: { kind: "map", fields: [] },
  object: {
    kind: "map",
    fields: [
      ["title", { kind: "text" }],
      ["items", { kind: "list", item: { kind: "map", fields: [] } }],
      ["nodes", { kind: "tree", item: { kind: "map", fields: [] } }],
      ["meta", { kind: "map", fields: [["note", { kind: "text" }]] }],
    ],
  },
};

interface Row {
  readonly value: Value;
  readonly entry?: Version;
}

interface Kept {
  readonly counter: number;
  /** What it writes, each character named by the token standing as it where it was keyed. */
  intent: Intent;
  ops: Edited[];
  readonly refused: boolean;
  /** What its replayed handler writes. */
  readonly handler: Handler;
  /** What it did once its call judged it: its intent, and its handler's own write after it; none
   * where the handler left the value it read. */
  effect: readonly Intent[];
  /** The deployment's correction, which its device applies after its ops. */
  correction?: Edited[];
  /** Its handler kept what it read: answered `replaced` with no correction, its device takes it
   * out of its view (docs/spec/fields/log.yaml, Prepared). */
  retracted?: true;
  /** The control version and row entry its view keyed against ({@link Pair}). */
  pair: Pair;
  /** Its declared argument: the field as its device's view renders it after its write. */
  readonly declared: Value;
  /** The version whose commit logged it. */
  logged?: number;
  /** Its push's hold folded it, so the commit at `logged` lands it (docs/spec/fields/log.yaml,
   * Hold). */
  held?: true;
  /** A refusal's code, typed or not. */
  code?: string;
  /** Refused by the fold after it logged, a marker naming it (docs/spec/fields/merge.yaml, Row),
   * or by the device keying it again. */
  flipped?: true;
  /** The digest of the row value it was keyed on while the field was unstarted: its push waits
   * for the chunk answer while the row holds another (docs/spec/fields/log.yaml, Unlanded). */
  seeded?: string;
}

/** The outside writes since the field's last fold, which its next fold adopts: each with the
 * version it committed at; the stages a row's view logged, each the count of writes its adoption
 * took; and how many stages a row logged since stood on, which the fold applies again before it
 * (docs/spec/fields/sequencer.yaml, Lag; docs/spec/fields/log.yaml, Adopted). */
interface Window {
  readonly writes: { readonly at: number; readonly intent: Intent }[];
  readonly stages: number[];
  saw: number;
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
  /** What a failure names it by. */
  readonly name: string;
  /** Its replica's writer as the driver sends it on a push, a held call and a status read: the
   * `0x03` namespace byte and a 16-byte author ({@link Owner}). */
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
  readonly check:
    | "read"
    | "lost"
    | "invariant"
    | "threw"
    | "refused"
    | "conflict"
    | "crossed"
    | "touched";
  readonly message: string;
}

/** A record's answer in a call: refused with a code, or logged with what it did. */
type Outcome =
  | { readonly record: Kept; readonly code: string }
  | {
      readonly record: Kept;
      readonly effect: readonly Intent[];
      readonly correction?: Edited[];
      readonly retracted?: true;
      /** Keyed on a seed the field moved off: run at head, its ops dropped. */
      readonly moved?: true;
    };

/** A growth sweep's meter (`growth.ts`): each step begun and ended, with what the deployment's
 * mutations spent so far, the row's value after it and the records it carried or folded. */
export interface Metered {
  begin(step: number, spent: Versions["metered"]): void;
  end(step: number, spent: Versions["metered"], value: Value, records: number): void;
}

export interface Ran {
  readonly failure?: Failure;
  /** {@link Costs}: each conflict and crossing the history met, one a class, judged beside its
   * values so neither hides the other. */
  readonly costs: readonly Failure[];
  readonly steps: number;
  readonly commits: number;
  readonly documents: number;
  /** Each push's records and its `fields.push` calls, a push beside another's (`with`) apart. */
  readonly pushed: Pushes;
}

export interface Pushes {
  readonly uncontended: { records: number; calls: number };
  readonly contended: { records: number; calls: number };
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
  readonly #store = new Versions((table, version) => this.#outside(table, version));
  readonly #costs = new Costs(this.#store);
  /** The version a push that logged began on, while the step after it has not run: a settle
   * next folds first on that snapshot, as a fold that began beside the push. */
  #beside: number | undefined;
  /** The row a push's run patched, its field's value and version entry: the application's row
   * lives in {@link System.#rows} alone, so the run's patch of it, a hold's fold or the entry of
   * ordered rows it left logged, is taken here and committed as the push's row
   * (docs/spec/fields/log.yaml, Hold; docs/spec/fields/merge.yaml, Versioned). */
  #stored: Row | undefined;
  readonly #tokens: Tokens;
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
  #window: Window | undefined;
  #log: string[] | undefined;
  readonly #deployment: Deployment;
  /** The records the step's push carried or its settle folded. */
  #carried = 0;
  readonly #pushed: Pushes = {
    uncontended: { records: 0, calls: 0 },
    contended: { records: 0, calls: 0 },
  };

  constructor(
    private readonly history: History,
    log = false,
    private readonly meter?: Metered,
    shape: Shape = SHAPES[history.kind],
  ) {
    this.#tokens = new Tokens(history.keys);
    this.#shape = shape;
    this.#deployment = new Deployment(this.#store, PLACE.table, [PLACE.name], this.#shape);
    this.#model = new Model(history.kind);
    this.#devices = Array.from({ length: history.devices }, (_, at) => ({
      name: `d${at + 1}`,
      writer: `03${`d${at + 1}`.repeat(16).slice(0, 32)}`,
      at: 0,
      online: true,
      counter: 0,
      offs: { next: 0 },
      answered: 0,
      records: [],
    }));
    if (log) this.#log = [];
  }

  /** The row a push's hold stored since the last look, taken. */
  #taken(): Row | undefined {
    const row = this.#stored;
    this.#stored = undefined;
    return row;
  }

  /** The application's row at `version`, as the deployment's reads of its table find it. */
  #outside(table: string, version: number): Doc | null | undefined {
    if (table !== PLACE.table) return undefined;
    const row = this.#rows[version];
    if (row === undefined) return null;
    return {
      _id: PLACE.rowId,
      _creationTime: 0,
      [PLACE.name]: row.value,
      ...(row.entry === undefined ? {} : { embedded: { versions: { [PLACE.name]: row.entry } } }),
    };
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

  /** The history run under the entropy its seed starts, as Convex seeds a mutation's draws, so a
   * run, its shrink and its replay draw the same version nonces and adoption writers. */
  async run(): Promise<Ran> {
    return await withEntropy(
      EPOCH,
      EntropyStream.seeded(`oracle:${this.history.seed}`),
      async () => await this.#run(),
    );
  }

  async #run(): Promise<Ran> {
    try {
      await this.#start();
      for (const [at, step] of this.history.steps.entries()) {
        this.#step = at;
        this.#say(Histories.line(step));
        this.#carried = 0;
        this.meter?.begin(at, this.#store.metered);
        if (step.t !== "settle") this.#beside = undefined;
        await this.#guard(() => this.#take(step));
        for (const line of this.#costs.conflicts(at)) this.#say(`cost: ${line}`);
        this.meter?.end(at, this.#store.metered, this.#row.value, this.#carried);
      }
      this.#step = this.history.steps.length;
      this.#beside = undefined;
      await this.#guard(() => this.#end());
      for (const line of this.#costs.conflicts(this.#step)) this.#say(`cost: ${line}`);
      const past = this.#store.past;
      if (past.size > 0)
        this.#fail(
          "invariant",
          `past Convex's bounds (8,192 items an array, 1 MiB a document): ${[...past].map(([what, most]) => `${what} ${most}`).join(", ")}`,
        );
      return this.#ran();
    } catch (error) {
      if (error instanceof Stop) return this.#ran(error.failure);
      throw error;
    }
  }

  #ran(failure?: Failure): Ran {
    return {
      ...(failure === undefined ? {} : { failure }),
      costs: this.#costs.failures,
      steps: this.history.steps.length,
      commits: this.#store.now,
      documents: ["chunkBodies", "chunkHeads", "chunkRows"].reduce(
        (sum, table) => sum + this.#store.count(table),
        0,
      ),
      pushed: this.#pushed,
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
    this.#store.op = "start";
    const seed = this.#tokens.seed(this.history.kind, this.history.size, this.history.named);
    const shown = await this.#store.read(0, async (ctx) => {
      const opened = await this.#open(ctx, seed);
      await opened.all();
      return await opened.render();
    });
    this.#seeded = Tokens.observe(this.history.kind, shown);
    this.#model.seed(this.#seeded);
    this.#commit({ value: seed }, true);
    // The state a device's push stamped first (docs/spec/sync/reset.md, Current), which a hosted
    // write reads before it writes (docs/spec/sync/reset.md, Hosted).
    const stamp = async (ctx: Ctx): Promise<void> =>
      await Reflect.apply(Stamp.admit, undefined, [this.#deployment.ctx(ctx, 0)]);
    if (this.history.unstarted) {
      await this.#store.write(stamp);
      this.#commit({ value: seed }, true);
      return;
    }
    await this.#store.write(async (ctx) => {
      await stamp(ctx);
      const store = written(ctx);
      await new Log(store, store).write({
        writer: STARTER,
        rows: [
          {
            field: FIELD,
            rowId: PLACE.rowId,
            name: PLACE.name,
            records: buffer(new Records([{ counter: 1, record: 0, ops: [] }]).encode(STARTER)),
            last: 1,
            seq: 1,
            wake: "w",
          },
        ],
        forget: [],
      });
    });
    this.#commit({ value: seed }, false);
    const folded = await this.#store.write(
      async (ctx) =>
        await new Folder(written(ctx)).run({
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
    // The starter's row holds one record of no ops, as no push logs a row of none: the fold that
    // starts the field gives its writer the dictionary's first index and counts it in the
    // control, and deletes the row. It stands for a start before the history.
    await this.#store.write(async (ctx) => {
      for (const logged of await ctx.db.query("chunkRows").collect())
        if (logged.writer === STARTER) await ctx.db.delete("chunkRows", logged._id);
    });
    this.#commit(row, true);
    this.#born = this.#store.now;
    for (const device of this.#devices) device.at = this.#store.now;
  }

  /** {@link Settled}: the settle's fold of the field over `row`; a record it would flip rolls it
   * back, and the field folds again a key at a time through the record's, flipping it there, as the
   * row's settle narrows to it and flips it at its one place. */
  async #fold(row: Row, snapshot?: number): Promise<Answer> {
    this.#store.op = "fold";
    const run = async (at: Row, cut?: Past, refused?: string): Promise<Answer> =>
      await this.#store.write(
        async (ctx) =>
          await new Folder(written(ctx)).run(
            {
              field: FIELD,
              ...PLACE,
              kind: this.#shape,
              value: at.value,
              rest: 0,
              ...(at.entry === undefined ? {} : { entry: at.entry }),
              ...(cut === undefined ? {} : { cut }),
            },
            undefined,
            Folder.flip(refused),
          ),
        cut === undefined && refused === undefined ? snapshot : undefined,
      );
    try {
      return await run(row);
    } catch (error) {
      if (Folder.flipped(error) === undefined) throw error;
    }
    const rows = await this.#store.read(
      this.#store.now,
      async (ctx) =>
        await written(ctx).rows(
          FIELD,
          UNFOLDED,
          BigInt(Number.MAX_SAFE_INTEGER),
          Number.MAX_SAFE_INTEGER,
        ),
    );
    const keys = rows.flatMap((doc) => Lines.keys(doc)).sort(pastOrder);
    let at = row;
    let shown: Answer | undefined;
    let last: Answer | undefined;
    let records = 0;
    let flipped = 0;
    let answer: Answer = { kind: "idle" };
    let committed = false;
    for (const key of keys) {
      // `#rows` is the application's row at each store version (`#outside`), and each key's fold
      // is a version of its own, holding the row the folds before it left; the settle journals the
      // last.
      if (committed) this.#commit(at, false);
      committed = true;
      try {
        answer = await run(at, key);
      } catch (error) {
        const code = Folder.flipped(error);
        if (code === undefined) throw error;
        answer = await run(at, key, code);
      }
      if (answer.kind !== "folded") continue;
      records += answer.records;
      flipped += answer.flipped;
      last = answer;
      at = {
        value: answer.shown ? answer.value : at.value,
        entry: answer.entered ? answer.version : at.entry,
      };
      if (answer.shown) shown = answer;
    }
    // Each key's fold commits its own row in the settle (`server/settle.ts`), so the value the
    // last shown fold left is the row's, and the entry the last fold's, whatever a later key's fold
    // showed (docs/spec/fields/merge.yaml, Versioned).
    if (last?.kind !== "folded") return answer;
    return {
      ...last,
      ...(shown?.kind === "folded" ? { value: shown.value, shown: true } : {}),
      records,
      flipped,
      more: answer.kind === "folded" && answer.more,
    };
  }

  /** The field as a reader at `ctx`'s version holds it, `value` adopted; or the first state an
   * unstarted one stands at, seeded from `value` and finished under the bound as `Head.open`
   * finishes it, the state a device seeding it keys against (docs/spec/fields/merge.yaml, Born). */
  async #open(ctx: Ctx, value: Value): Promise<Field> {
    const reads = queried(ctx);
    const stored = await Field.open(reads, FIELD, this.#shape, { kind: "value", value });
    const field =
      stored ??
      Field.seeded(
        reads,
        Field.first({ field: FIELD, ...PLACE }, this.#shape, value),
        this.#shape,
        value,
      );
    await field.adopted(value);
    await field.lay();
    return field;
  }

  async #take(step: Step): Promise<void> {
    switch (step.t) {
      case "write":
        return await this.#write(step.d, step.pick, step.at, false, decodeHandler(step.run));
      case "refuse": {
        const device = this.#devices[step.d];
        if (device === undefined || !device.online) return;
        await this.#write(step.d, step.pick, step.at, true);
        return await this.#push(step.d, 0);
      }
      case "push": {
        const began = this.#store.now;
        await this.#push(step.d, step.stale, step.raced);
        if (step.with !== undefined)
          await this.#push(step.with, step.stale, undefined, began, true);
        return;
      }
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
      for (let unsent = Number.POSITIVE_INFINITY; ;) {
        await this.#push(at, 0);
        const left = device.records.filter(
          (record) => record.logged === undefined && record.code === undefined,
        ).length;
        if (left === 0 || left >= unsent) break;
        unsent = left;
      }
    }
    await this.#settle();
    for (const at of this.#devices.keys()) await this.#sync(at);
    for (const device of this.#devices)
      for (const record of device.records) {
        if (record.code === undefined) continue;
        if (record.code.includes("INVARIANT"))
          this.#fail("invariant", `record ${device.name}#${record.counter} refused ${record.code}`);
        if (!record.refused && record.flipped !== true)
          this.#fail(
            "refused",
            `record ${device.name}#${record.counter} refused ${record.code}, which the model applies`,
          );
      }
    const row = this.#row.value;
    const differs = this.#model.differs(Tokens.observe(this.history.kind, row));
    if (differs !== undefined) this.#fail("lost", `final row: ${differs}`);
    for (const device of this.#devices) await this.#rotated(device);
  }

  /** `device`'s writer retired for a fresh one whose push 0 took over its pushes past its last,
   * filed in the root's ancestry as the fresh writer's first admitted push files it, then a status
   * read of its last placed record through `embedded:pull`, which names the successor
   * (docs/spec/sync/peers.yaml, Moved), and its index in the field's dictionary as the device's
   * own view finds it ({@link Indexed}). Its root is the replica id its author stands for. */
  async #rotated(device: Device): Promise<void> {
    const root = device.writer.slice(2);
    const fresh = `03e${device.writer.slice(3)}`;
    const writers = [device.writer, fresh].map((hex) => {
      const bytes = Hex.decode(hex);
      if (bytes === undefined) throw new EmbeddedInvariantError(`oracle: writer ${hex} not hex`);
      return new Writer(bytes);
    });
    const [retired, successor] = writers;
    if (retired === undefined || successor === undefined) return;
    const from = device.counter + 1;
    await this.#store.write(async (ctx) => {
      const ancestry: Ancestry = Reflect.construct(Ancestry, [ctx.db]);
      await ancestry.file(root, retired, undefined, {});
      await ancestry.file(root, successor, undefined, { from });
    });
    const now = this.#store.now;
    const answer = await this.#store.read(
      now,
      async (ctx) =>
        await this.#deployment.pull(ctx, now, {
          kind: "status",
          writer: device.writer,
          field: FIELD,
          record: device.counter,
        }),
    );
    const next: unknown = Reflect.get(Object(answer), "next");
    if (Reflect.get(Object(next), "writer") !== fresh || Reflect.get(Object(next), "from") !== from)
      this.#fail(
        "read",
        `status of ${device.name}'s record ${device.counter} after its rotation names no successor from ${from}: ${JSON.stringify(answer)}`,
      );
    const index: unknown = Reflect.get(Object(answer), "index");
    const own = await this.#store.read(now, async (ctx) => await System.#own(ctx, device.writer));
    const placed = device.records.some(
      (record) =>
        record.logged !== undefined &&
        !record.refused &&
        record.code === undefined &&
        record.flipped !== true &&
        record.retracted !== true,
    );
    if ((index ?? PENDING) !== own || (placed && index === undefined))
      this.#fail(
        "read",
        `status of ${device.name}'s record ${device.counter} answers index ${String(index)}, its dictionary ${own}${placed ? ", a record of its placed" : ""}`,
      );
  }

  /** Records of `device` its view at `version` holds pending: not refused, and unfolded there. */
  #pending(device: Device, version: number): Kept[] {
    return device.records.filter(
      (record) =>
        !record.refused &&
        record.code === undefined &&
        (record.logged === undefined ||
          !this.#settled.some(
            (settled, at) =>
              settled &&
              (at > (record.logged ?? 0) || (record.held === true && at === record.logged)) &&
              at <= version,
          )),
    );
  }

  /** The records `device`'s view shows at `version`: its pending ones, and each its handler will
   * refuse, unsent like any other until a call answers it. */
  #shown(device: Device, version: number): Kept[] {
    const standing = new Set(this.#pending(device, version));
    return device.records.filter(
      (record) =>
        standing.has(record) ||
        (record.refused && record.logged === undefined && record.code === undefined),
    );
  }

  /** The model's view for `device`: the model at its version, with its records there unlanded. */
  #view(device: Device): Model {
    const model = (this.#models[device.at] ?? this.#model).copy();
    for (const record of this.#shown(device, device.at))
      if (record.logged === undefined || record.logged > device.at)
        for (const intent of record.effect) model.apply(intent);
    return model;
  }

  /** The index the field's dictionary gives `writer` at `ctx`'s version, or {@link PENDING}: what a
   * view applies its own records under, as `Head.open` applies a writer's own rows. */
  static async #own(ctx: Ctx, writer: string): Promise<number> {
    return (await queried(ctx).name(FIELD, writer))?.index ?? PENDING;
  }

  /** A record of its device's applied to `opened` as its device holds it: its ops, then the
   * correction its call answered. A fold that cut a chunk past its bound (a paste) retires its
   * incarnation, which this process's device, the deployment's `Field` standing in for the
   * device's Rust held state, cannot route: such a record lands by its effect, keyed again as a
   * seed-keyed one is. */
  async #land(opened: Field, held: Kept, own: number, device: Device): Promise<void> {
    if (held.retracted === true) return;
    if (await System.#placed(opened, held, own)) {
      for (const ops of [held.ops, held.correction ?? []])
        if (ops.length > 0) await opened.apply(ops, own, await opened.judge(ops, own));
      return;
    }
    const tie = writerTie(device.writer);
    for (const intent of held.effect) {
      await opened.all();
      const next = Tokens.apply(this.history.kind, await opened.render(), intent);
      if (next === undefined) continue;
      const minted = Field.spell(opened.diff(next, Author.device(own), tie, device.offs), own);
      const ops = Addressed.decode(Addressed.encode(minted, tie), tie);
      await opened.apply(ops, own, await opened.judge(ops, own));
    }
  }

  /** Whether every chunk `held`'s ops and correction name stands in the landed head's router. */
  static async #placed(this: void, opened: Field, held: Kept, own: number): Promise<boolean> {
    try {
      for (const ops of [held.ops, held.correction ?? []])
        if (ops.length > 0) await opened.judge(ops, own);
      return true;
    } catch (error) {
      if (invariant(error) && message(error).includes("holds no incarnation")) return false;
      throw error;
    }
  }

  /** The pair a device's view at `ctx`'s version keys against: an unstarted field's names the
   * digest of the row value its seed stands on. */
  #pair(opened: Field, stored: boolean, version: number): Pair {
    const row = this.#rows[version];
    return {
      ...(stored ? { control: opened.control.version } : { seed: digest(row?.value ?? null) }),
      ...(row?.entry === undefined ? {} : { row: row.entry }),
    };
  }

  async #write(
    d: number,
    pick: number,
    at: number,
    refused: boolean,
    handler: Handler = { kind: "as" },
  ): Promise<void> {
    const device = this.#devices[d];
    if (device === undefined) return;
    const tie = writerTie(device.writer);
    const value = this.#rows[device.at]?.value ?? null;
    const pending = this.#shown(device, device.at);
    const model = this.#view(device);
    const { record, shown } = await this.#store.read(device.at, async (ctx) => {
      const unstarted =
        (await Field.open(queried(ctx), FIELD, this.#shape, { kind: "value", value })) ===
        undefined;
      const opened = await this.#open(ctx, value);
      const own = await System.#own(ctx, device.writer);
      for (const held of pending) await this.#land(opened, held, own, device);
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
          handler,
          effect: [model.ids(intent)],
          pair: this.#pair(opened, !unstarted, device.at),
          ...(unstarted ? { seeded: digest(value) } : {}),
          declared: await opened.render(),
        },
        shown: await opened.render(),
      };
    });
    device.counter += 1;
    device.records.push(record);
    this.#say(`d${d + 1} #${record.counter} ${JSON.stringify(record.intent)}`);
    if (this.#settled[device.at] === true) {
      if (!refused) model.apply(record.intent);
      if (!refused) this.#hold(`d${d + 1}'s own view after its write`, shown, model);
    }
  }

  /** The device's unsent records in one push call ({@link System.#call}), its view read `stale`
   * versions back, `contended` where it began beside another's. A call its view or log reads unread is rolled back
   * whole and sent again whole, as the device sends it ({@link Push.unread}). Records keyed on
   * an unstarted field's value the row no longer holds wait for the chunk answer: the device lands
   * the field as it stands and keys them again there (docs/spec/fields/log.yaml, Unlanded). A
   * `raced` plain write commits once the device found its records keyed and before its push does,
   * so a record seeded on the value it replaced runs at head, its ops dropped. A push `began` on
   * an older version runs its transaction on that snapshot, beside the pushes committed since, as
   * Convex runs a mutation that began before them, never before the view its records are keyed on,
   * which the device read before it sent them. */
  async #push(
    d: number,
    stale: number,
    raced?: { readonly pick: number; readonly at: number },
    began = this.#store.now,
    contended = false,
  ): Promise<void> {
    const device = this.#devices[d];
    if (device === undefined || !device.online) return;
    const waiting = device.records.some(
      (record) =>
        record.logged === undefined &&
        record.code === undefined &&
        record.seeded !== undefined &&
        record.seeded !== digest(this.#row.value),
    );
    if (waiting) {
      device.at = this.#store.now;
      await this.#rekey(d, device.at);
    }
    const sending = device.records.filter(
      (record) => record.logged === undefined && record.code === undefined,
    );
    if (sending.length === 0) return;
    this.#carried = sending.length;
    if (raced !== undefined) await this.#plain(raced.pick, raced.at);
    const before = this.#row;
    const seed = await this.#store.read(
      this.#store.now,
      async (ctx) =>
        (await Field.open(queried(ctx), FIELD, this.#shape, { kind: "value", value: before.value }))
          ?.control.seed ?? digest(before.value),
    );
    const now = Math.min(Math.max(began, device.at), this.#store.now);
    const checked = Math.max(this.#born, now - stale);
    let whole = false;
    let outcomes: readonly Outcome[] = [];
    let view = checked;
    /** The crossings of the attempt that commits: an attempt OCC retries is Convex's to run again. */
    let crossed = this.#deployment.crossed.length;
    this.#store.op = "push";
    for (;;)
      try {
        ({ outcomes, view } = await this.#store.write(async (ctx) => {
          // An attempt OCC retries stored nothing: its row is the next attempt's to store.
          this.#taken();
          crossed = this.#deployment.crossed.length;
          return await this.#call(ctx, device, sending, stale, whole, seed);
        }, now));
        break;
      } catch (error) {
        if (Push.rekeyed(error)) {
          this.#say(`d${d + 1}'s call keyed on a replaced state: keyed again and sent again`);
          device.at = this.#store.now;
          await this.#rekey(d, device.at);
          return await this.#push(d, stale);
        }
        if (whole || !Push.unread(error)) throw error;
        this.#say(`d${d + 1}'s call read unread: sent again whole`);
        whole = true;
      }
    const calls = this.#deployment.crossed.slice(crossed);
    const pushes = calls.filter((name) => name === Deployment.PUSH).length;
    const tally = contended ? this.#pushed.contended : this.#pushed.uncontended;
    tally.records += sending.length;
    tally.calls += pushes;
    if (pushes < calls.length || pushes > 2 * sending.length)
      this.#costs.add(
        this.#step,
        "crossed",
        `push crosses the component: ${calls.length} calls (${calls.join(", ")}) for ${sending.length} record(s), each one ${Deployment.PUSH} and its one rerun allowed`,
      );
    let logged = false;
    const ahead = outcomes.some((outcome) => !("code" in outcome)) ? this.#stood(view) : [];
    for (const outcome of outcomes) {
      const { record } = outcome;
      if ("code" in outcome) {
        record.code = outcome.code;
        continue;
      }
      logged = true;
      record.logged = this.#store.now;
      record.effect = outcome.effect;
      if (outcome.correction !== undefined) record.correction = outcome.correction;
      if (outcome.retracted === true) record.retracted = true;
      if (outcome.moved === true) {
        record.ops = [];
        if (outcome.retracted !== true && outcome.correction === undefined)
          this.#fail(
            "lost",
            `record ${device.name}#${record.counter} keyed on a moved seed answered applied, its ops dropped`,
          );
      }
      const effect = outcome.effect;
      this.#change((model) => model.ahead(effect, ahead), record);
    }
    device.answered = this.#store.now;
    // docs/spec/fields/merge.yaml, Versioned
    const stored = this.#taken();
    const committed = Versions.ts(this.#store.now);
    const unfolded =
      logged &&
      (await this.#store.read(this.#store.now, async (ctx) =>
        (await ctx.db.query("chunkRows").collect()).some(
          (row) => row.writer === device.writer && row.ts === committed,
        ),
      ));
    const held = unfolded ? undefined : stored;
    if (
      logged &&
      (await this.#store.read(
        this.#store.now,
        async (ctx) => (await ctx.db.query("chunkRows").first()) !== null,
      ))
    )
      this.#beside = now;
    // A moved record's correction is keyed on the head its call seeded from the row at `now`,
    // which its answer's chunks land on the device (docs/spec/fields/log.yaml, Unlanded).
    if (outcomes.some((outcome) => "moved" in outcome)) device.at = now;
    this.#commit(
      stored ?? before,
      (held !== undefined || !logged) && this.#settled[this.#settled.length - 1] === true,
    );
    if (held !== undefined) {
      for (const outcome of outcomes) if (!("code" in outcome)) outcome.record.held = true;
      const shown = Tokens.observe(this.history.kind, held.value);
      this.#change((model) => {
        model.adopt();
        model.base(shown);
      });
    }
    this.#say(
      `d${d + 1} pushed ${sending.length}${whole ? " whole" : ""} (checked at v${checked} of v${this.#store.now - 1}): ${outcomes
        .map((outcome) =>
          "code" in outcome
            ? outcome.code
            : "retracted" in outcome
              ? `retracted (${outcome.record.handler.kind})`
              : outcome.correction === undefined
                ? "applied"
                : `replaced (${outcome.record.handler.kind})`,
        )
        .join(", ")}`,
    );
  }

  /** A record as its device sends its held field: its rows by container, its declared whole
   * value's argument, and the pair it keyed against. */
  static #held(record: Kept, tie: Tie): HeldField {
    return {
      ...PLACE,
      field: FIELD,
      counter: record.counter,
      rows: record.ops.map((edited) => ({
        address: [...edited.address],
        row: buffer(new Chunk(edited.ops).encode(Chunk.OWN, tie)),
      })),
      argument: "value",
      pair: record.pair,
    };
  }

  /** A row logged by a view at version `view`: the stage its adoption took, logged where it took
   * writes no stage did; and the outside writes it folds before, those of every stage past the
   * ones it or a row logged before it stood on (docs/spec/fields/log.yaml, Adopted). */
  #stood(view: number): Intent[] {
    const window = this.#window;
    if (window === undefined) return [];
    const seen = window.writes.filter((write) => write.at <= view).length;
    const last = window.stages[window.stages.length - 1] ?? 0;
    if (seen > last) {
      window.stages.push(seen);
      this.#change((model) => model.log(view));
    }
    let level = 0;
    for (const [at, stage] of window.stages.entries()) if (stage <= seen) level = at + 1;
    window.saw = Math.max(window.saw, level);
    const from = window.stages[window.saw - 1] ?? 0;
    return window.writes.slice(from).map((write) => write.intent);
  }

  /** The device's records in one call: each run of them its one `fields.push`, as
   * `server/runs.ts` makes it, over the row its run read, handed back once when a record's declared
   * argument is not `render(S + ops)`, its run's last, and cut where a record is refused, a wait helps or the stale
   * view is not the transaction's own (`component/chunked/unpushed.ts`). */
  async #call(
    ctx: Ctx,
    device: Device,
    sending: readonly Kept[],
    stale: number,
    whole: boolean,
    seed: string,
  ): Promise<{ outcomes: Outcome[]; view: number }> {
    const checked = Math.max(this.#born, ctx.version - stale);
    const outcomes: Outcome[] = [];
    const model = this.#model.copy();
    model.adopt(ctx.version);
    const argued = new Map<number, Value>();
    const rejects = new Map<number, string>();
    let reach = Number.POSITIVE_INFINITY;
    for (let from = 0; from < sending.length;) {
      const first = sending[from];
      if (first === undefined) break;
      const code = first.refused ? "EMBEDDED_REJECTED" : rejects.get(first.counter);
      if (code !== undefined) {
        outcomes.push({ record: first, code });
        from += 1;
        continue;
      }
      const run: Kept[] = [];
      for (const record of sending.slice(from, from + reach)) {
        if (record.refused || rejects.has(record.counter)) break;
        run.push(record);
      }
      const trial = model.copy();
      try {
        const passed = await this.#pass(ctx, device, run, trial, checked, whole, seed, argued);
        outcomes.push(...passed);
        // As `server/call.ts` answers the record whose handler threw after its call's one run.
        const thrown = sending[from + passed.length];
        if (thrown?.refused === true) outcomes.push({ record: thrown, code: "EMBEDDED_REJECTED" });
        return { outcomes, view: ctx.version };
      } catch (error) {
        const unpush = Unpushed.decode(error);
        if (unpush === undefined) throw error;
        switch (unpush.kind) {
          case "argued": {
            const value = unpush.values[0]?.value;
            if (argued.has(unpush.counter) || value === undefined)
              throw new EmbeddedInvariantError("oracle: a record argued twice");
            argued.set(unpush.counter, value);
            reach = sending.findIndex(({ counter }) => counter === unpush.counter) - from + 1;
            continue;
          }
          case "refused":
            rejects.set(
              unpush.counter,
              unpush.held.find((answer) => answer.verdict === "refused")?.code ?? unpush.error.code,
            );
            continue;
          case "held":
            if (run.length > 1) {
              reach = 1;
              continue;
            }
            this.#say(`${device.name}'s record #${first.counter} waits: its row narrowed`);
            return { outcomes, view: ctx.version };
          case "unsnapshot":
            this.#say(`${device.name}'s call ended: its view not its transaction's snapshot`);
            return { outcomes, view: ctx.version };
        }
      }
    }
    return { outcomes, view: ctx.version };
  }

  /** One run of `run`, its records' handlers as their run leaves the field and its one
   * `fields.push`, whose folds `server/carry.ts` writes into the row: rolled back whole where the
   * push throws. */
  async #pass(
    ctx: Ctx,
    device: Device,
    run: readonly Kept[],
    model: Model,
    checked: number,
    whole: boolean,
    seed: string,
    argued: ReadonlyMap<number, Value>,
  ): Promise<Outcome[]> {
    const tie = writerTie(device.writer);
    const { db } = ctx;
    const app = {
      ...this.#deployment.ctx(ctx, checked),
      db: {
        ...db,
        patch: async (table: string, id: string, patch: Record<string, Value>) => {
          if (table !== PLACE.table) return await db.patch(table, id, patch);
          // The row lives in `#rows`; an empty patch reads it as Convex's patch does and writes nothing.
          await db.patch(table, id, {});
          const before = this.#stored ?? this.#row;
          const entry = entryOf({ embedded: patch.embedded ?? null }, PLACE.name) ?? before.entry;
          const value = patch[PLACE.name];
          this.#stored = {
            value: value === undefined ? before.value : Registry.value(value),
            ...(entry === undefined ? {} : { entry }),
          };
        },
      },
    };
    const carry: Carry = Reflect.construct(Carry, [
      app,
      this.#deployment.installation,
      { writer: device.writer, forget: [], whole },
      undefined,
    ]);
    const restore = ctx.mark();
    try {
      const ran: { record: Kept; effect: Intent[]; moved: boolean }[] = [];
      const receipts: Receipts = Reflect.construct(Receipts, [ctx.db, device.writer]);
      const bases = {
        stale: (): boolean => true,
        stood: async (table: string, rowId: string) =>
          checked !== ctx.version ? undefined : await this.#deployment.stood(checked, table, rowId),
      };
      for (const record of run) {
        await carry.read([PLACE], bases);
        const held = System.#held(record, tie);
        const value = argued.get(record.counter) ?? record.declared;
        const declared = digest(value);
        const moved =
          record.pair.control === undefined &&
          record.pair.seed !== undefined &&
          record.pair.seed !== seed;
        let effect: Intent[] = moved ? [] : [record.intent];
        let left: Left = { kind: "unwritten" };
        if (record.handler.kind === "as") left = { kind: "wrote", digest: declared };
        else if (record.handler.kind === "more") {
          const { next, intent } = this.#tokens.write(
            this.history.kind,
            value,
            record.handler.pick,
            record.handler.at,
          );
          const resolving = model.copy();
          if (!moved) resolving.apply(record.intent);
          effect = [...effect, resolving.ids(intent)];
          const wrote = digest(next);
          left = { kind: "wrote", digest: wrote, ...(wrote === declared ? {} : { value: next }) };
        }
        for (const intent of effect) model.apply(intent);
        carry.add({
          counter: record.counter,
          ...(argued.has(record.counter) ? { argued: true as const } : {}),
          declared,
          wrote: left.kind === "wrote" ? [{ table: PLACE.table, rowId: PLACE.rowId }] : [],
          held: [{ ...held, left }],
        });
        await receipts.file({
          counter: record.counter,
          at: ctx.db.vars.commitTs,
          claim: "",
          seed: new ArrayBuffer(0),
          outcome: "merge",
        });
        ran.push({ record, effect, moved });
      }
      await receipts.close();
      const answer = await this.#deployment.push(ctx, checked, carry.take());
      await carry.enter(answer);
      return ran.map(({ record, effect, moved }): Outcome => {
        const verdict = Paged.decode(
          answer.records.find(({ counter }) => counter === record.counter)?.held ?? [],
        )[0];
        if (verdict?.verdict === "refused")
          return { record, code: verdict.code ?? "EMBEDDED_REJECTED" };
        const correction =
          verdict?.verdict === "replaced" && verdict.correction !== undefined
            ? Addressed.decode(new Uint8Array(verdict.correction), tie)
            : undefined;
        const retracted = verdict?.verdict === "replaced" && verdict.correction === undefined;
        return {
          record,
          effect: retracted ? [] : effect,
          ...(correction === undefined ? {} : { correction }),
          ...(retracted ? { retracted: true as const } : {}),
          ...(moved ? { moved: true as const } : {}),
        };
      });
    } catch (error) {
      restore();
      this.#taken();
      throw error;
    }
  }

  /** A server mutation's write of the field, the component's `chunks.hosted` as
   * `server/mutation.ts` calls it: its `S` read on a snapshot `stale` versions back. */
  async #hosted(pick: number, at: number, stale: number): Promise<void> {
    this.#change((model) => model.adopt());
    const before = this.#row;
    const viewed = await this.#store.read(this.#store.now, async (ctx) => {
      const shown = await Host.view(queried(ctx), FIELD, this.#shape, before.value);
      if (shown.value !== undefined) return { value: shown.value, seen: shown.counter };
      if (
        (await Field.open(queried(ctx), FIELD, this.#shape, {
          kind: "value",
          value: before.value,
        })) === undefined
      )
        return { value: before.value, seen: shown.counter };
      const opened = await this.#open(ctx, before.value);
      await opened.all();
      return { value: await opened.render(), seen: shown.counter };
    });
    const view = viewed.value;
    const { next, intent } = this.#tokens.write(this.history.kind, view, pick, at);
    const version = Math.max(this.#born, this.#store.now - stale);
    this.#store.op = "hosted";
    const logged = await this.#store.write(
      async (ctx) =>
        await this.#deployment.hosted(ctx, version, {
          field: FIELD,
          ...PLACE,
          kind: this.#shape,
          value: before.value,
          rest: 0,
          ...(before.entry === undefined ? {} : { entry: before.entry }),
          written: next,
          ...(viewed.seen === undefined ? {} : { seen: viewed.seen }),
        }),
    );
    const resolved = this.#model.ids(intent);
    const owner: Hosted = {};
    const row =
      typeof logged === "string" && logged !== "unchanged" && logged !== "reset"
        ? logged
        : undefined;
    if (row !== undefined) this.#hostings.set(row, owner);
    if (row !== undefined) this.#stood(this.#store.now);
    this.#change((model) => model.apply(resolved), owner);
    const folded: unknown = Reflect.get(Object(logged), "folded");
    const shown =
      Reflect.get(Object(folded), "kind") === "folded" &&
      Reflect.get(Object(folded), "shown") === true;
    const value: unknown = Reflect.get(Object(folded), "value");
    const entry = entryOf(
      {
        embedded: {
          versions: {
            [PLACE.name]:
              Reflect.get(Object(folded), "entered") === true
                ? Reflect.get(Object(folded), "version")
                : undefined,
          },
        },
      },
      PLACE.name,
    );
    this.#commit(
      row !== undefined
        ? before
        : entry === undefined
          ? { ...before, value: next }
          : {
              value: !shown ? next : value === undefined ? before.value : Registry.value(value),
              entry,
            },
      row === undefined && this.#settled[this.#settled.length - 1] === true,
    );
    if (shown && entry !== undefined) {
      const rendered = Tokens.observe(this.history.kind, this.#row.value);
      this.#change((model) => model.base(rendered));
    }
    this.#say(`hosted ${JSON.stringify(intent)} (read at v${version})`);
  }

  async #plain(pick: number, at: number): Promise<void> {
    const before = this.#row;
    const unstarted = await this.#store.read(
      this.#store.now,
      async (ctx) =>
        (await Field.open(queried(ctx), FIELD, this.#shape, {
          kind: "value",
          value: before.value,
        })) === undefined,
    );
    if (!unstarted && !Tokens.identified(this.history.kind, before.value)) return;
    const { next, intent } = this.#tokens.write(this.history.kind, before.value, pick, at);
    this.#store.op = "plain";
    await this.#store.write(async () => undefined);
    const version = this.#store.now;
    if (unstarted) {
      const shown = Tokens.observe(this.history.kind, next);
      this.#change((model) => {
        model.apply(intent);
        model.base(shown);
      });
    } else {
      const plain = Tokens.plain(this.history.kind, next, intent);
      if (plain === undefined) this.#change((model) => model.apply(intent));
      else this.#change((model) => model.plain(version, plain.text, plain.fresh, plain.part));
      this.#window ??= { writes: [], stages: [], saw: 0 };
      this.#window.writes.push({ at: version, intent });
    }
    this.#commit(
      { ...before, value: next },
      unstarted && this.#settled[this.#settled.length - 1] === true,
    );
    this.#say(`plain ${JSON.stringify(intent)}`);
  }

  async #settle(): Promise<void> {
    this.#change((model) => model.adopt());
    this.#window = undefined;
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
      const beside = this.#beside;
      this.#beside = undefined;
      if (beside !== undefined)
        this.#say(`fold on v${beside}, beside the push that committed after it`);
      const answer = await this.#fold(before, beside).finally(() => {
        console.log = log;
      });
      for (const args of said)
        if (args[0] === "embedded-flipped") this.#say(`hosted row flipped: ${String(args[2])}`);
      folds += 1;
      if (answer.kind === "folded") this.#carried += answer.records;
      this.#say(
        answer.kind === "folded"
          ? `fold: ${answer.records} record(s), shown ${answer.shown}, more ${answer.more}`
          : `fold: ${answer.kind}`,
      );
      const done = beside === undefined && (answer.kind === "idle" || !answer.more || folds >= 64);
      const row =
        answer.kind === "folded"
          ? {
              value: answer.shown ? answer.value : before.value,
              entry: answer.entered ? answer.version : before.entry,
            }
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
        this.#say(`fold flipped ${device.name}#${record.counter}: ${record.code}`);
        if (record.code.includes("INVARIANT"))
          this.#fail(
            "invariant",
            `the fold flipped ${device.name}#${record.counter} ${record.code}`,
          );
      }
    }
    if (moved) this.#rebuild();
  }

  async #sync(d: number): Promise<void> {
    const device = this.#devices[d];
    if (device === undefined || !device.online) return;
    // A device never lands a state older than one it re-keyed its records on (a push's wait on
    // its chunk answer moved it there): it holds the view it has until a newer one settles.
    const settled = this.#settled.lastIndexOf(true);
    if (settled < device.at) return;
    await this.#answered(d, device.at, settled);
    device.at = settled;
    const shown = await this.#rekey(d, device.at);
    this.#hold(`d${d + 1}'s view after a sync`, shown, this.#view(device));
  }

  /** The chunk answer device `d` at version `from` reads at `to` carries every chunk of the field
   * that differs from the one it holds, a re-seed's past its version among them
   * (docs/spec/fields/log.yaml, Reseeded). */
  async #answered(d: number, from: number, to: number): Promise<void> {
    if (from === to) return;
    const held = await this.#store.read(from, async (ctx) => {
      const value = this.#rows[from]?.value ?? null;
      const opened = await Field.open(queried(ctx), FIELD, this.#shape, { kind: "value", value });
      if (opened === undefined || opened.first !== undefined) return undefined;
      return { version: opened.control.version, chunks: await System.#chunks(opened) };
    });
    if (held === undefined) return;
    const missed = await this.#store.read(to, async (ctx) => {
      const value = this.#rows[to]?.value ?? null;
      const answer = await new Answers(queried(ctx)).chunks(
        FIELD,
        this.#shape,
        value,
        undefined,
        held.version,
      );
      if (answer.kind !== "started" || answer.raw !== undefined) return [];
      const carried = new Map(answer.chunks.map(({ inc, chunk }) => [inc, chunk]));
      const now = await System.#chunks(await this.#open(ctx, value));
      return [...now]
        .filter(([inc, chunk]) =>
          [held.chunks.get(inc), carried.get(inc)].every(
            (has) => has === undefined || !sameBytes(has, chunk),
          ),
        )
        .map(([inc]) => inc);
    });
    if (missed.length > 0)
      this.#fail(
        "read",
        `d${d + 1}'s chunk answer at ${JSON.stringify(held.version)}: chunks ${missed.join(", ")} differ from its version's and are not carried`,
      );
    await this.#roomed(d, to);
  }

  /** {@link Placed}: an answer at the field's own version, naming every other device's writer as
   * one whose room records it holds, carries each counter the deployment folded of that writer,
   * which a room frame landing after the device reached that version forgets by. */
  async #roomed(d: number, to: number): Promise<void> {
    const roomed = this.#devices.filter((_, at) => at !== d).map(({ writer }) => writer);
    const dropped = await this.#store.read(to, async (ctx) => {
      const reads = queried(ctx);
      const value = this.#rows[to]?.value ?? null;
      const opened = await Field.open(reads, FIELD, this.#shape, { kind: "value", value });
      if (opened === undefined || opened.first !== undefined) return [];
      const version = opened.control.version;
      const answer = await new Answers(queried(ctx)).chunks(
        FIELD,
        this.#shape,
        value,
        undefined,
        version,
        undefined,
        [],
        undefined,
        roomed,
      );
      if (answer.kind === "unstarted") return [];
      const told = new Map((answer.members ?? []).map((each) => [each.writer, each.folded]));
      const out: string[] = [];
      for (const writer of roomed) {
        const folded = (await reads.name(FIELD, writer))?.folded;
        if (folded !== undefined && told.get(writer) !== folded)
          out.push(`${writer} folded through ${folded}, told ${told.get(writer)}`);
      }
      return out.map((each) => `at ${JSON.stringify(version)}: ${each}`);
    });
    if (dropped.length > 0)
      this.#fail("read", `d${d + 1}'s follow naming its room writers: ${dropped.join("; ")}`);
  }

  static async #chunks(field: Field): Promise<Map<number, Uint8Array>> {
    const chunks = new Map<number, Uint8Array>();
    for (const part of field.parts)
      for (const each of part.container.router.entries)
        chunks.set(each.inc, await part.container.document(each.inc, "chunk"));
    return chunks;
  }

  /** Device `d`'s view over the field at `version`, as its held state lands it: its own logged
   * records applied first, then each unsent one. A record keyed on the log keeps its ops, whose
   * keys stand on any later head, a cell the head deleted anchoring its neighbours
   * (docs/spec/fields/merge.yaml, Unsettled; docs/spec/fields/conflicts.yaml, Tombstone), stamped
   * with the landed head's pair as the device stamps a record at send. Only one keyed on a seed is
   * keyed again from its intent, a seed's keys being its value's positions
   * (docs/spec/fields/log.yaml, Unlanded): an intent anchors an insert by the characters beside
   * it, so one whose neighbours the head deleted would land at the end. */
  async #rekey(d: number, version: number): Promise<Value> {
    const device = this.#devices[d];
    if (device === undefined) return null;
    const value = this.#rows[version]?.value ?? null;
    const pending = this.#shown(device, version);
    const model = this.#view(device);
    const tie = writerTie(device.writer);
    return await this.#store.read(version, async (ctx) => {
      const unstarted =
        (await Field.open(queried(ctx), FIELD, this.#shape, { kind: "value", value })) ===
        undefined;
      const opened = await this.#open(ctx, value);
      const own = await System.#own(ctx, device.writer);
      for (const held of pending) {
        if (held.logged !== undefined) {
          if (!unseeded(held.pair.control, opened.control.seeded))
            await this.#land(opened, held, own, device);
          continue;
        }
        if (
          held.pair.control !== undefined &&
          !unstarted &&
          !unseeded(held.pair.control, opened.control.seeded) &&
          (await System.#placed(opened, held, own))
        ) {
          held.pair = this.#pair(opened, true, version);
          await this.#land(opened, held, own, device);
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
        held.intent = model.ids(held.intent);
        held.effect = [held.intent];
        held.pair = this.#pair(opened, !unstarted, version);
        if (unstarted) held.seeded = digest(value);
        else delete held.seeded;
        await opened.apply(held.ops, own, await opened.judge(held.ops, own));
      }
      await opened.all();
      return await opened.render();
    });
  }
}
