/**
 * One history run against the deployment's real write endpoints over a versioned in-memory store:
 * each record a device sends is one call of `_embedded/write/notes:write` (`server/write.ts`,
 * `server/replay.ts`), whose handler does what the history's does ({@link Sheet}) and which crosses
 * into the component once (`component/writes.ts`, `component/push.ts`); a record the call refuses
 * is filed through `_embedded/writer:ask`; a server mutation's write is the same mutation run
 * hosted, a plain write a patch of the row, and a settle every job the calls scheduled. A device is
 * the engine's TypeScript port authoring its records over its own view (the head at the version it
 * last synced, adopted, with its records the view does not hold applied pending); the device's Rust
 * held state is not in this process.
 *
 * After every step the reads are held to the {@link Model}: a device's own view after each of its
 * writes, offline included (its last synced state and its unsent writes); the row after every
 * settle, and the head's render beside it; a device's view after a sync at a settled version.
 * At the end every device comes online and pushes, the field settles and each device syncs: no
 * write lost, each in the final state or refused with a typed code, each push crossing the
 * component once, and no `EMBEDDED_INVARIANT` at any step.
 */
import { ConvexError, type GenericValidator, type Value } from "convex/values";

import type { Owner } from "../../../../docs/spec/fields/ids.yaml";
import type { Indexed, Placed } from "../../../../docs/spec/sync/peers.yaml";

import { Addressed } from "../../src/component/chunked/addressed";
import { Field, PENDING } from "../../src/component/chunked/field";
import { ConvexReads } from "../../src/component/chunked/reads";
import { Answers } from "../../src/component/chunked/answer";
import { sameBytes } from "../../src/component/sequenced/bytes";
import { writerTie } from "../../src/component/chunked/records";
import { type Pair, type Version, digest, unseeded } from "../../src/component/chunked/version";
import { Author } from "../../src/sequence/chunk/author";
import type { Edited } from "../../src/sequence/chunk/fold";
import { Row as Chunk } from "../../src/sequence/chunk/op";
import { emptyValue, type Kind as Shape } from "../../src/sequence/schema";
import { equalValues } from "../../src/sequence/values";
import { EntropyStream, withEntropy } from "../../src/lib/entropy";
import { record as recordOf } from "../../src/lib/record";
import type { Refusal } from "../../src/lib/write";
import { entryOf } from "../../src/server/settles";
import { Transport } from "../../src/server/transport";
import { Lineage } from "../../src/component/sequenced/lineage";
import { Ancestry } from "../../src/component/sequenced/ancestry";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/generated";
import { Hex } from "../../src/lib/digest";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Writer } from "../../src/sequence/writer";
import { App, type Keyed, Sheet } from "./app";
import { Costs } from "./costs";
import { Registry } from "./registry";
import type { Handler, History, Step } from "./history";
import { Histories, decodeHandler } from "./history";
import { type Intent, Model } from "./model";
import { type Ctx, Versions } from "./store";
import { Tokens } from "./values";

const TABLE = App.TABLE;
const NAME = "body";
/** The replica whose push 0 starts the field, standing for a start before the history. */
const STARTER = "5e".repeat(16);
const EPOCH = 1_700_000_000_000;
/** The most job runs one settle takes before it is no settle. */
const JOBS = 400;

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
  /** What its handler writes. */
  readonly handler: Handler;
  /** The control version and row entry its view keyed against ({@link Pair}). */
  pair: Pair;
  /** Its declared argument: the field as its device's view renders it after its write. */
  readonly declared: Value;
  /** The version whose commit applied it. */
  logged?: number;
  /** The deployment answered it, applied or refused. */
  filed?: true;
  /** A refusal's code, typed or not. */
  code?: string;
  /** Refused by the device keying it again. */
  flipped?: true;
  /** The digest of the row value it was keyed on while the field was unstarted: its push waits
   * for the chunk answer while the row holds another (docs/spec/fields/log.yaml, Rekeyed). */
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

interface Device {
  /** What a failure names it by. */
  readonly name: string;
  /** The replica id its pushes name. */
  readonly replica: string;
  /** Its replica's writer: the `0x03` namespace byte and a 16-byte author ({@link Owner}). */
  readonly writer: string;
  /** The version its view stands on. */
  at: number;
  online: boolean;
  /** The last counter it spent: a replica's first record is its push 0. */
  counter: number;
  /** The clock its writes mint from, kept across its records as the device's containers keep
   * theirs (`crates/storage/src/held/containers/read.rs`, `edits`). */
  readonly offs: { next: number };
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

/** A growth sweep's meter (`growth.ts`): each step begun and ended, with what the deployment's
 * mutations spent so far, the row's value after it and the records it carried or folded. */
export interface Metered {
  begin(step: number, spent: Versions["metered"]): void;
  end(step: number, spent: Versions["metered"], value: Value, records: number): void;
}

export interface Ran {
  readonly failure?: Failure;
  /** {@link Costs}: each conflict the history met, one a class, judged beside its values so neither
   * hides the other. */
  readonly costs: readonly Failure[];
  readonly steps: number;
  readonly commits: number;
  readonly documents: number;
}

const buffer = (bytes: Uint8Array): ArrayBuffer => new Uint8Array(bytes).buffer;

const queried = (ctx: Ctx): ConvexReads => Reflect.construct(ConvexReads, [ctx]);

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
  readonly #store = new Versions(undefined, new Map([[App.TABLE, App.NUMBER]]));
  readonly #registry = new Registry(this.#store);
  readonly #costs = new Costs(this.#store);
  readonly #tokens: Tokens;
  /** The application's row at each version. */
  readonly #rows: Row[] = [];
  readonly #models: Model[] = [];
  /** Each version: a device may sync to it, no outside write since the last settle. */
  readonly #settled: boolean[] = [];
  readonly #devices: Device[];
  readonly #sheet: Sheet;
  readonly #shape: Shape;
  #model: Model;
  #step = 0;
  /** The row's id, and the field as a device names it (`Lineage.ref`). */
  #id = "";
  #field = "";
  /** The version the field started at: no snapshot a step reads is older (a stale snapshot is a
   * recent one, and a field is started long before the writes a history draws). */
  #born = 0;
  #window: Window | undefined;
  #log: string[] | undefined;
  /** The records the step's push sent. */
  #carried = 0;

  constructor(
    private readonly history: History,
    log = false,
    private readonly meter?: Metered,
  ) {
    this.#tokens = new Tokens(history.keys);
    const body: GenericValidator = Sheet.body(history.kind, history.keys);
    this.#sheet = new Sheet({ [NAME]: body });
    this.#sheet.register(this.#registry);
    this.#shape = this.#sheet.kind(NAME);
    this.#model = new Model(history.kind);
    this.#devices = Array.from({ length: history.devices }, (_, at) => {
      const replica = `d${at + 1}`.repeat(16).slice(0, 32);
      return {
        name: `d${at + 1}`,
        replica,
        writer: Hex.encode(Writer.replica(replica).bytes),
        at: 0,
        online: true,
        counter: -1,
        offs: { next: 0 },
        records: [],
      };
    });
    if (log) this.#log = [];
  }

  /** The application's row as `version` holds it, an absent field its kind's empty value. */
  async #read(version: number): Promise<Row> {
    const doc = await this.#store.read(version, async (ctx) =>
      this.#id === "" ? null : await ctx.app.get(TABLE, this.#id),
    );
    const value: unknown = Reflect.get(Object(doc), NAME);
    const entry = entryOf(Registry.document(doc), NAME);
    return {
      value: value === undefined ? (emptyValue(this.#shape) ?? null) : Registry.value(value),
      ...(entry === undefined ? {} : { entry }),
    };
  }

  #say(line: string): void {
    this.#log?.push(`  [${this.#step}] ${line}`);
  }

  get #row(): Row {
    const row = this.#rows[this.#rows.length - 1];
    if (row === undefined) throw new Stop({ step: this.#step, check: "threw", message: "no row" });
    return row;
  }

  /** Each version committed since the last look, the model as it stands and `settled`. */
  async #commit(settled: boolean): Promise<void> {
    while (this.#rows.length <= this.#store.now) {
      this.#rows.push(await this.#read(this.#rows.length));
      this.#models.push(this.#model.copy());
      this.#settled.push(settled);
    }
  }

  get #quiet(): boolean {
    return this.#settled[this.#settled.length - 1] === true;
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
        await this.#guard(() => this.#take(step));
        for (const line of this.#costs.conflicts(at)) this.#say(`cost: ${line}`);
        this.meter?.end(at, this.#store.metered, this.#row.value, this.#carried);
      }
      this.#step = this.history.steps.length;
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
      documents: ["chunkBodies", "chunkHeads"].reduce(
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
    this.#store.op = "start";
    const seed = this.#tokens.seed(this.history.kind, this.history.size, this.history.named);
    this.#id = await this.#store.write(
      async (ctx) => await ctx.app.insert(TABLE, { [NAME]: seed }),
    );
    this.#field = Lineage.ref(TABLE, this.#id, NAME);
    const shown = await this.#store.read(this.#store.now, async (ctx) => {
      const opened = await this.#open(ctx, seed);
      await opened.all();
      return await opened.render();
    });
    this.#model.seed(Tokens.observe(this.history.kind, shown));
    await this.#commit(this.history.unstarted);
    if (!this.history.unstarted) {
      // Its one record holds no ops and its handler writes nothing: the fold starts the field.
      await this.#registry.mutation(
        `${App.WRITE}:write`,
        Sheet.sent(
          STARTER,
          0,
          [
            {
              table: TABLE,
              rowId: this.#id,
              name: NAME,
              field: this.#field,
              counter: 0,
              rows: [],
              pair: { seed: digest(seed) },
            },
          ],
          { id: this.#id, value: seed, how: "kept" },
        ),
      );
      await this.#drain();
      await this.#commit(true);
    }
    this.#born = this.#store.now;
    for (const device of this.#devices) device.at = this.#store.now;
  }

  async #drain(): Promise<void> {
    const { failed } = await this.#registry.drain(JOBS);
    if (failed.length > 0) this.#fail("threw", `a scheduled job failed: ${failed.join("; ")}`);
  }

  /** The field as a reader at `ctx`'s version holds it, `value` adopted; or the first state an
   * unstarted one stands at, seeded from `value` and finished under the bound as `Head.open`
   * finishes it, the state a device seeding it keys against (docs/spec/fields/merge.yaml, Born). */
  async #open(ctx: Ctx, value: Value): Promise<Field> {
    const reads = queried(ctx);
    const stored = await Field.open(reads, this.#field, this.#shape, { kind: "value", value });
    const field =
      stored ??
      Field.seeded(reads, Field.first(this.#place, this.#shape, value), this.#shape, value);
    await field.adopted(value);
    await field.lay();
    return field;
  }

  get #place(): { field: string; table: string; rowId: string; name: string } {
    return { field: this.#field, table: TABLE, rowId: this.#id, name: NAME };
  }

  async #take(step: Step): Promise<void> {
    switch (step.t) {
      case "write":
        return await this.#write(step.d, step.pick, step.at, false, decodeHandler(step.run));
      case "refuse": {
        const device = this.#devices[step.d];
        if (device === undefined || !device.online) return;
        await this.#write(step.d, step.pick, step.at, true);
        return await this.#push(step.d);
      }
      case "push": {
        const began = this.#store.now;
        await this.#push(step.d, step.raced);
        if (step.with !== undefined) await this.#push(step.with, undefined, began);
        return;
      }
      case "hosted":
        return await this.#hosted(step.pick, step.at, step.stale, step.also);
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
        await this.#push(at);
        const left = device.records.filter((record) => record.filed !== true).length;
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
   * filed in the root's ancestry as the fresh writer's first admitted push files it, after an
   * ordinary later writer of the root that moved nothing, so the successor is the move's own
   * edge and never the root's chronological next, then a status
   * read of its last placed record through `embedded:pull`, which names the successor
   * (docs/spec/sync/peers.yaml, Moved), and its index in the field's dictionary as the device's
   * own view finds it ({@link Indexed}). Its root is the replica id its author stands for. */
  async #rotated(device: Device): Promise<void> {
    // A device that pushed nothing holds no admission row to ask about.
    if (device.counter < 0) return;
    const root = device.replica;
    const fresh = `03e${device.writer.slice(3)}`;
    const later = `03d${device.writer.slice(3)}`;
    const writers = [device.writer, fresh, later].map((hex) => {
      const bytes = Hex.decode(hex);
      if (bytes === undefined) throw new EmbeddedInvariantError(`oracle: writer ${hex} not hex`);
      return new Writer(bytes);
    });
    const [retired, successor, unmoved] = writers;
    if (retired === undefined || successor === undefined || unmoved === undefined) return;
    const from = device.counter + 1;
    await this.#store.write(async (ctx) => {
      const ancestry: Ancestry = Reflect.construct(Ancestry, [ctx.db]);
      await ancestry.file(root, retired, undefined, {});
      await ancestry.file(root, unmoved, undefined, {});
      await ancestry.file(root, successor, undefined, { moved: { from, succeeds: retired.hex } });
    });
    const now = this.#store.now;
    const answer = await this.#registry.query(Registry.PULLS.status, {
      writer: device.writer,
      field: this.#field,
      record: device.counter,
    });
    const next: unknown = Reflect.get(Object(answer), "next");
    if (Reflect.get(Object(next), "writer") !== fresh || Reflect.get(Object(next), "from") !== from)
      this.#fail(
        "read",
        `status of ${device.name}'s record ${device.counter} after its rotation names no successor from ${from}: ${JSON.stringify(answer)}`,
      );
    const index: unknown = Reflect.get(Object(answer), "index");
    const own = await this.#store.read(
      now,
      async (ctx) => await System.#own(ctx, this.#field, device.writer),
    );
    const placed = device.records.some(
      (record) => record.logged !== undefined && record.handler.kind !== "kept",
    );
    if ((index ?? PENDING) !== own || (placed && index === undefined))
      this.#fail(
        "read",
        `status of ${device.name}'s record ${device.counter} answers index ${String(index)}, its dictionary ${own}${placed ? ", a record of its placed" : ""}`,
      );
  }

  /** Records of `device` its view at `version` shows pending: not refused, and not applied by a
   * commit that version holds. */
  #shown(device: Device, version: number): Kept[] {
    return device.records.filter(
      (record) =>
        record.code === undefined && (record.logged === undefined || record.logged > version),
    );
  }

  /** The model's view for `device`: the model at its version, with its records there unlanded. */
  #view(device: Device): Model {
    const model = (this.#models[device.at] ?? this.#model).copy();
    for (const record of this.#shown(device, device.at)) model.apply(record.intent);
    return model;
  }

  /** The index the field's dictionary gives `writer` at `ctx`'s version, or {@link PENDING}: what a
   * view applies its own records under, as `Head.open` applies a writer's own rows. */
  static async #own(ctx: Ctx, field: string, writer: string): Promise<number> {
    const reads = queried(ctx);
    const last = (await reads.head(field))?.last;
    if (last?.writer === writer) return last.index;
    return (await reads.name(field, writer))?.index ?? PENDING;
  }

  /** A record of its device's applied to `opened` as its device holds it: its ops. A fold that cut
   * a chunk past its bound (a paste) retires its incarnation, which this process's device, the
   * deployment's `Field` standing in for the device's Rust held state, cannot route: such a record
   * lands by its intent, keyed again as a seed-keyed one is. */
  async #land(opened: Field, held: Kept, own: number, device: Device): Promise<void> {
    if (await System.#placed(opened, held, own)) {
      if (held.ops.length > 0) await opened.write([{ edits: held.ops, own, judge: "bytes" }]);
      return;
    }
    const tie = writerTie(device.writer);
    await opened.all();
    const next = Tokens.apply(this.history.kind, await opened.render(), held.intent);
    if (next === undefined) return;
    const minted = Field.spell(await opened.diff(next, Author.device(own), tie, device.offs), own);
    const ops = Addressed.decode(Addressed.encode(minted, tie), tie);
    await opened.write([{ edits: ops, own, judge: "bytes" }]);
  }

  /** Whether every chunk `held`'s ops name stands in the landed head's router: one whose map a
   * fold collected (docs/spec/fields/merge.yaml, Floor) stands in none. */
  static async #placed(this: void, opened: Field, held: Kept, own: number): Promise<boolean> {
    try {
      return held.ops.length === 0 || (await opened.knows(held.ops, own));
    } catch (error) {
      if (System.#rekeys(error)) return false;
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
        (await Field.open(queried(ctx), this.#field, this.#shape, { kind: "value", value })) ===
        undefined;
      const opened = await this.#open(ctx, value);
      const own = await System.#own(ctx, this.#field, device.writer);
      for (const held of pending) await this.#land(opened, held, own, device);
      await opened.all();
      const view = await opened.render();
      const { next, intent } = this.#tokens.write(this.history.kind, view, pick, at);
      const minted = Field.spell(
        await opened.diff(next, Author.device(own), tie, device.offs),
        own,
      );
      const ops = Addressed.decode(Addressed.encode(minted, tie), tie);
      await opened.write([{ edits: ops, own, judge: "bytes" }]);
      return {
        record: {
          counter: device.counter + 1,
          intent: model.ids(intent),
          ops,
          refused,
          handler,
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

  /** The device's unfiled records, one a call of the write endpoint in order, as the device
   * pipelines them (docs/spec/sync/push.yaml, Batch, Serial). Records keyed on an unstarted
   * field's value the row no longer holds wait for the chunk answer: the device lands the field as
   * it stands and keys them again there (docs/spec/fields/log.yaml, Rekeyed). A `raced` plain write
   * commits once the device found its records keyed and before its push does. A push `began` on an
   * older version runs its transaction on that snapshot, beside the pushes committed since, as
   * Convex runs a mutation that began before them, never before the view its records are keyed on.
   * `rekeyed`: the counter the deployment last asked to be keyed again. */
  async #push(
    d: number,
    raced?: { readonly pick: number; readonly at: number },
    began = this.#store.now,
    rekeyed?: number,
  ): Promise<void> {
    const device = this.#devices[d];
    if (device === undefined || !device.online) return;
    const waiting = device.records.some(
      (record) =>
        record.filed !== true &&
        record.code === undefined &&
        record.seeded !== undefined &&
        record.seeded !== digest(this.#row.value),
    );
    if (waiting) {
      device.at = this.#store.now;
      await this.#rekey(d, device.at);
    }
    const sending = device.records.find((record) => record.filed !== true);
    if (sending === undefined) return;
    if (sending.code !== undefined) {
      await this.#ask(device, sending, { code: "EMBEDDED_REJECTED", reason: sending.code });
      return await this.#push(d);
    }
    this.#carried += 1;
    if (raced !== undefined) await this.#plain(raced.pick, raced.at);
    const before = this.#row;
    const seed = await this.#store.read(
      this.#store.now,
      async (ctx) =>
        (
          await Field.open(queried(ctx), this.#field, this.#shape, {
            kind: "value",
            value: before.value,
          })
        )?.control.seed ?? digest(before.value),
    );
    const at = Math.min(Math.max(began, device.at), this.#store.now);
    const moved =
      sending.pair.control === undefined &&
      sending.pair.seed !== undefined &&
      sending.pair.seed !== seed;
    const effect: Intent[] = moved || sending.handler.kind === "kept" ? [] : [sending.intent];
    const more =
      sending.handler.kind === "more"
        ? this.#tokens.write(
            this.history.kind,
            sending.declared,
            sending.handler.pick,
            sending.handler.at,
          ).next
        : undefined;
    const sent = Sheet.sent(
      device.replica,
      sending.counter,
      [this.#held(sending, writerTie(device.writer))],
      {
        id: this.#id,
        value: sending.declared,
        how: sending.refused ? "refused" : sending.handler.kind,
        ...(more === undefined ? {} : { more }),
      },
    );
    this.#registry.costs();
    const crossings = this.#crossings;
    const conflicts = this.#store.conflicts.length;
    let thrown: unknown;
    try {
      await this.#registry.mutation(`${App.WRITE}:write`, sent, at);
    } catch (error) {
      if (!(error instanceof ConvexError)) throw error;
      thrown = error.data;
    }
    if (thrown !== undefined) {
      const data = recordOf(thrown);
      const kind = data?.["kind"];
      // A handler's throw rolls the call back before it crosses.
      const expected = sending.refused ? 0 : 1;
      if (this.#crossings - crossings !== expected)
        this.#fail(
          "crossed",
          `the push of ${device.name}#${sending.counter}, answered ${String(kind)}, crossed the component ${this.#crossings - crossings} times, ${expected} expected`,
        );
      await this.#commit(this.#quiet);
      if (kind === "rekey" && rekeyed !== sending.counter) {
        this.#say(`d${d + 1}'s call keyed on a replaced state: keyed again and sent again`);
        device.at = this.#store.now;
        await this.#rekey(d, device.at);
        return await this.#push(d, undefined, this.#store.now, sending.counter);
      }
      const refused = kind === "refused" ? System.#refusal(data?.["error"]) : undefined;
      if (refused === undefined)
        this.#fail(
          "threw",
          `the push of ${device.name}#${sending.counter} threw ${JSON.stringify(thrown)}`,
        );
      await this.#ask(device, sending, refused);
      this.#say(`d${d + 1} pushed #${sending.counter}: ${refused.code}`);
      return await this.#push(d);
    }
    const [op, ...rest] = this.#registry.costs();
    if (op === undefined || rest.length > 0 || op.crossed.length !== 1)
      this.#fail(
        "crossed",
        `the push of ${device.name}#${sending.counter} crossed the component ${op?.crossed.length ?? 0} times (${op?.crossed.join(", ") ?? ""}), once expected`,
      );
    // A retried attempt ran again on the newest version.
    const view = this.#store.conflicts.length > conflicts ? this.#store.now - 1 : at;
    sending.filed = true;
    sending.logged = this.#store.now;
    const stood = this.#stood(view);
    /** docs/spec/mutations/revisions.yaml, Displaced */
    const merged = this.#model.copy();
    merged.ahead(moved ? [] : [sending.intent], stood);
    /** What stood before the push. */
    const held = this.#model.copy();
    held.ahead([], stood);
    this.#model.ahead(effect, stood);
    if (more !== undefined) {
      this.#model = new Model(this.history.kind);
      this.#model.seed(Tokens.observe(this.history.kind, more));
    }
    const after = await this.#read(this.#store.now);
    // docs/spec/fields/log.yaml, Hold: the push folds its record in its transaction.
    this.#model.adopt();
    this.#model.base(Tokens.observe(this.history.kind, after.value));
    /** A row that still holds what stood leaves only what the writer sent to keep. */
    const argued = new Model(this.history.kind);
    argued.seed(Tokens.observe(this.history.kind, sending.declared));
    const only =
      merged.differs(Tokens.observe(this.history.kind, after.value)) !== undefined &&
      (await this.#displaced(
        merged,
        more === undefined ? undefined : held,
        held.differs(Tokens.observe(this.history.kind, after.value), true) === undefined
          ? argued
          : undefined,
        // Order and tokens the merge lacks lose nothing, so they ask for no revision.
        merged.differs(Tokens.observe(this.history.kind, after.value), true) !== undefined,
        `${device.name}#${sending.counter}`,
      ));
    // Only the argument holds what the writer did, so the row is what stands.
    if (only) {
      this.#model = new Model(this.history.kind);
      this.#model.seed(Tokens.observe(this.history.kind, after.value));
    }
    await this.#commit(this.#quiet);
    this.#say(
      `d${d + 1} pushed #${sending.counter} (${sending.handler.kind}) at v${view} of v${this.#store.now - 1}${moved ? ", its seed moved" : ""}`,
    );
    await this.#push(d);
  }

  /** A push that left the row lacking some of its merge keeps the merge as a `replaced` revision,
   * one written whole may keep what stood before instead; whether only the argument it sent is
   * kept (docs/spec/mutations/revisions.yaml, Displaced). */
  async #displaced(
    merged: Model,
    held: Model | undefined,
    argued: Model | undefined,
    lacks: boolean,
    pushed: string,
  ): Promise<boolean> {
    const listed: unknown = await this.#registry.query("rev:list", {
      where: { table: TABLE, rowId: this.#id, lineage: this.#id },
      paginationOpts: { numItems: 1000, cursor: null },
    });
    const page: unknown[] = Reflect.get(Object(listed), "page") ?? [];
    const seen = page.flatMap((revision) => {
      if (Reflect.get(Object(revision), "origin") !== "replaced") return [];
      const value = recordOf(Reflect.get(Object(revision), "value"))?.[NAME] as Value | undefined;
      return [Tokens.observe(this.history.kind, value)];
    });
    if (seen.some((each) => merged.differs(each) === undefined)) return false;
    if (argued !== undefined && seen.some((each) => argued.differs(each) === undefined))
      return true;
    const covered = seen.some(
      (each) =>
        merged.differs(each, true) === undefined ||
        (held !== undefined && held.differs(each, true) === undefined),
    );
    if (lacks && !covered)
      this.#fail("lost", `no revision holds what the push of ${pushed} would have merged`);
    return false;
  }

  /** The application's calls of the component so far, each attempt's. */
  get #crossings(): number {
    let sum = 0;
    for (const calls of this.#registry.entered.values()) sum += calls;
    return sum;
  }

  /** A record the device holds refused, filed as the device files it
   * (docs/spec/sync/push.yaml, Refused). */
  async #ask(device: Device, record: Kept, error: Refusal): Promise<void> {
    if (!error.code.startsWith("EMBEDDED_"))
      this.#fail("refused", `${device.name}#${record.counter} refused untyped ${error.code}`);
    const answer = await this.#registry.mutation(App.ASK, {
      contract: CURRENT_WIRE_CONTRACT_ID,
      standing: Sheet.standing(device.replica),
      asked: [],
      refused: [
        { counter: record.counter, seed: Sheet.seed(device.replica, record.counter), error },
      ],
    });
    const answers: unknown = Reflect.get(Object(answer), "answers");
    const [first]: unknown[] = Array.isArray(answers) ? answers : [];
    if (Reflect.get(Object(Reflect.get(Object(first), "receipt")), "kind") !== "refused")
      this.#fail(
        "threw",
        `the refusal of ${device.name}#${record.counter} answered ${JSON.stringify(answer, (_, each: unknown) => (typeof each === "bigint" ? `${each}n` : each))}`,
      );
    record.filed = true;
    record.code = error.code;
    await this.#commit(this.#quiet);
  }

  static #refusal(this: void, error: unknown): Refusal | undefined {
    const code = recordOf(error)?.["code"];
    if (code !== "EMBEDDED_REJECTED" && code !== "EMBEDDED_INADMISSIBLE") return undefined;
    const reason = recordOf(error)?.["reason"];
    return { code, ...(typeof reason === "string" ? { reason } : {}) };
  }

  static #rekeys(this: void, error: unknown): boolean {
    return error instanceof ConvexError && recordOf(error.data)?.[Transport.REKEY] === true;
  }

  /** A record as its device sends its held field: its rows by container, its declared whole
   * value's argument, and the pair it keyed against. */
  #held(record: Kept, tie: ReturnType<typeof writerTie>): Keyed {
    return {
      table: TABLE,
      rowId: this.#id,
      name: NAME,
      field: this.#field,
      counter: record.counter,
      rows: record.ops.map((edited) => ({
        address: [...edited.address],
        row: buffer(new Chunk(edited.ops).encode(Chunk.OWN, tie)),
      })),
      argument: "value",
      pair: record.pair,
      ...(equalValues(record.declared, emptyValue(this.#shape) ?? null)
        ? { emptied: true as const }
        : {}),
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
      this.#model.log(view);
    }
    let level = 0;
    for (const [at, stage] of window.stages.entries()) if (stage <= seen) level = at + 1;
    window.saw = Math.max(window.saw, level);
    const from = window.stages[window.saw - 1] ?? 0;
    return window.writes.slice(from).map((write) => write.intent);
  }

  /** A server mutation's write of the field, the application's mutation run hosted: it writes over
   * the row as a handler reads it, its component calls' stale reads `stale` versions back. */
  async #hosted(pick: number, at: number, stale: number, also?: number): Promise<void> {
    this.#model.adopt();
    const before = this.#row;
    const viewed = Registry.value(await this.#registry.mutation(`${TABLE}:read`, { id: this.#id }));
    const first = this.#tokens.write(this.history.kind, viewed, pick, at);
    const second =
      also === undefined
        ? undefined
        : this.#tokens.write(this.history.kind, first.next, pick, also);
    const next = second?.next ?? first.next;
    const intents = second === undefined ? [first.intent] : [first.intent, second.intent];
    this.#registry.older = Math.min(stale, this.#store.now - this.#born);
    try {
      await this.#registry.mutation(`${TABLE}:write`, { id: this.#id, value: next, how: "as" });
    } finally {
      this.#registry.older = 0;
    }
    const resolved = intents.map((intent) => this.#model.ids(intent));
    for (const intent of resolved) this.#model.apply(intent);
    const after = await this.#read(this.#store.now);
    await this.#commit(this.#quiet);
    // docs/spec/fields/log.yaml, Adopted
    if (!equalValues(after.value, before.value))
      this.#model.base(Tokens.observe(this.history.kind, after.value));
    this.#say(`hosted ${JSON.stringify(intents)}`);
  }

  async #plain(pick: number, at: number): Promise<void> {
    const before = this.#row;
    const unstarted = await this.#store.read(
      this.#store.now,
      async (ctx) =>
        (await Field.open(queried(ctx), this.#field, this.#shape, {
          kind: "value",
          value: before.value,
        })) === undefined,
    );
    if (!unstarted && !Tokens.identified(this.history.kind, before.value)) return;
    const { next, intent } = this.#tokens.write(this.history.kind, before.value, pick, at);
    this.#store.op = "plain";
    await this.#store.write(async (ctx) => await ctx.app.patch(TABLE, this.#id, { [NAME]: next }));
    const version = this.#store.now;
    if (unstarted) {
      const shown = Tokens.observe(this.history.kind, next);
      this.#model.apply(intent);
      this.#model.base(shown);
    } else {
      const plain = Tokens.plain(this.history.kind, next, intent);
      if (plain === undefined) this.#model.apply(intent);
      else this.#model.plain(version, plain.text, plain.fresh, plain.part);
      this.#window ??= { writes: [], stages: [], saw: 0 };
      this.#window.writes.push({ at: version, intent });
    }
    await this.#commit(unstarted && this.#quiet);
    this.#say(`plain ${JSON.stringify(intent)}`);
  }

  async #settle(): Promise<void> {
    this.#model.adopt();
    this.#window = undefined;
    this.#store.op = "settle";
    await this.#store.write(async () => undefined);
    await this.#drain();
    await this.#commit(true);
    this.#hold("the row after a settle", this.#row.value);
    const shown = Tokens.observe(this.history.kind, this.#row.value);
    this.#model.base(shown);
    const value = this.#row.value;
    const rendered = await this.#store.read(this.#store.now, async (ctx) => {
      const opened = await this.#open(ctx, value);
      await opened.all();
      return await opened.render();
    });
    this.#hold("the head's render after a settle", rendered);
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
      const opened = await Field.open(queried(ctx), this.#field, this.#shape, {
        kind: "value",
        value,
      });
      if (opened === undefined || opened.first !== undefined) return undefined;
      return { version: opened.control.version, chunks: await System.#chunks(opened) };
    });
    if (held === undefined) return;
    const missed = await this.#store.read(to, async (ctx) => {
      const value = this.#rows[to]?.value ?? null;
      const answer = await new Answers(queried(ctx)).chunks(
        this.#field,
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
      const opened = await Field.open(reads, this.#field, this.#shape, { kind: "value", value });
      if (opened === undefined || opened.first !== undefined) return [];
      const version = opened.control.version;
      const answer = await new Answers(queried(ctx)).chunks(
        this.#field,
        this.#shape,
        value,
        undefined,
        version,
        undefined,
        undefined,
        roomed,
      );
      if (answer.kind === "unstarted") return [];
      const told = new Map((answer.members ?? []).map((each) => [each.writer, each.folded]));
      const out: string[] = [];
      for (const writer of roomed) {
        // The newest writer's entry is the head's `last` (`component/chunked/dictionary.ts`).
        const last = (await reads.head(this.#field))?.last;
        const folded = (last?.writer === writer ? last : await reads.name(this.#field, writer))
          ?.folded;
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
   * (docs/spec/fields/log.yaml, Mapped): an intent anchors an insert by the characters beside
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
        (await Field.open(queried(ctx), this.#field, this.#shape, { kind: "value", value })) ===
        undefined;
      const opened = await this.#open(ctx, value);
      const own = await System.#own(ctx, this.#field, device.writer);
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
        const minted = Field.spell(
          await opened.diff(next, Author.device(own), tie, device.offs),
          own,
        );
        held.ops = Addressed.decode(Addressed.encode(minted, tie), tie);
        held.intent = model.ids(held.intent);
        held.pair = this.#pair(opened, !unstarted, version);
        if (unstarted) held.seeded = digest(value);
        else delete held.seeded;
        await opened.write([{ edits: held.ops, own, judge: "bytes" }]);
      }
      await opened.all();
      return await opened.render();
    });
  }
}
