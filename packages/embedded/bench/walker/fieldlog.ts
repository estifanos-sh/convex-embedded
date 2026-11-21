import { randomBytes } from "node:crypto";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { ConvexError, type Value } from "convex/values";

import {
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
} from "../../src/contract/wire";
import { Lineage } from "../../src/component/sequenced/lineage";
import { Writer } from "../../src/sequence/id";
import type { Edit } from "../../src/sequence/op";
import { Fold } from "../../src/sequence/fold/field";
import { type Op, Ops, Row } from "../../src/sequence/fold/row";
import { PENDING } from "../../src/sequence/fold/rows";
import type { Kind } from "../../src/sequence/schema";
import { canonicalJson } from "../../src/lib/hash";
import { record } from "../../src/lib/record";
import { Kinds } from "../../src/server/kinds";
import schema from "../linear/convex/schema";
import { Marks } from "../marks";
import { FieldAuth } from "./fieldauth";
import { FieldBorn } from "./fieldborn";
import { FieldCut } from "./fieldcut";
import { FieldFinish } from "./fieldfinish";
import { FieldGates } from "./fieldgates";
import { FieldHeads } from "./fieldheads";
import { FieldSeed } from "./fieldseed";
import { FieldLoad } from "./fieldload";
import { Spelled } from "./spelled";
import { FieldReview } from "./fieldreview";
import type {
  Bounded,
  Cursor,
  Exit,
  Forced,
  Highest,
  Intervals,
  Rendered,
  Slice,
} from "../../../../docs/spec/fields/log.yaml";

const push = makeFunctionReference<"mutation">("embedded:push");
const pull = makeFunctionReference<"query">("embedded:pull");
const seedNotes = makeFunctionReference<"mutation">("notes:seed");
const seedWatch = makeFunctionReference<"mutation">("watch:seed");
const bumpWatch = makeFunctionReference<"mutation">("watch:bump");
const seedPlain = makeFunctionReference<"mutation">("controls:seed");
const bumpPlain = makeFunctionReference<"mutation">("controls:bump");
const rowsPlain = makeFunctionReference<"query">("controls:rows");
const row = makeFunctionReference<"query">("fieldlog:row");
const kindsRow = makeFunctionReference<"query">("fieldlog:kind");
const seedKinds = makeFunctionReference<"mutation">("kinds:seed");
const busy = makeFunctionReference<"query">("fieldlog:busy");
const control = makeFunctionReference<"query">("fieldlog:control");
const hold = makeFunctionReference<"mutation">("fieldlog:hold");
const release = makeFunctionReference<"mutation">("fieldlog:release");
const probe = makeFunctionReference<"mutation">("fieldlog:probe");
const probed = makeFunctionReference<"query">("fieldlog:probed");
const lagging = makeFunctionReference<"mutation">("fieldlog:lagging");

const TABLE = "notes";
const FIELD = "plain";

/**
 * The notes' collaborative fields a load types into, each with its kind and the mutations that
 * write it whole: `plain`, an `e.text` the chunked store holds, and `body`, an `e.rich` the
 * sequenced store holds. Each mutation's argument is named as its field.
 */
const TYPED = {
  plain: { kind: { kind: "text" }, set: "notes:set", run: "notes:setRun" },
  body: { kind: { kind: "rich" }, set: "notes:write", run: "notes:writeRun" },
} as const satisfies { [field: string]: { kind: Kind; set: string; run: string } };

export type Typed = keyof typeof TYPED;

function decodeTyped(field: string): Typed | undefined {
  return field === "plain" || field === "body" ? field : undefined;
}
const RUNTIME = { schemaHash: "", moduleGraphHash: "", contractId: CURRENT_WIRE_CONTRACT_ID };
const SEED_STEP = 64;
const RECORD_COMMANDS = 256;
const VALUE_BYTES = 1_048_576 - 1024;

interface Answer {
  readonly outcome: string;
  readonly readyThrough: number;
  readonly stamp?: number;
  readonly error?: { readonly code?: string; readonly refusal?: string; readonly reason?: string };
  readonly effects?: { readonly inserts?: readonly { readonly id: string }[] };
  readonly fields?: readonly {
    readonly field: string;
    readonly row?: ArrayBuffer;
    readonly carried?: readonly ArrayBuffer[];
    readonly spent?: readonly { readonly writer: ArrayBuffer; readonly counter: number }[];
  }[];
}

interface Page {
  readonly changes?: readonly {
    readonly table: string;
    readonly rowId: string;
    readonly caps?: readonly { readonly field: string; readonly cap: string }[];
  }[];
}

export interface Spent {
  runs: number;
  documents: number;
  bytes: number;
  writes: number;
  occ: number;
  seconds: number;
  conflicted: Set<string>;
  arguments: number;
  calls: number;
  tails: number;
  results: number;
  largest: number;
  threw: number;
  shown: string[];
  queries: number;
}

const crossed = (
  event: Record<string, unknown>,
): { sizes: number[][]; tails: number; threw: number; shown: string[]; queries: number } => {
  const sizes: number[][] = [];
  const shown: string[] = [];
  let threw = 0;
  let tails = 0;
  let queries = 0;
  for (const line of Array.isArray(event.logLines) ? event.logLines : []) {
    const messages: unknown =
      typeof line === "object" && line !== null ? Reflect.get(line, "messages") : undefined;
    if (!Array.isArray(messages) || messages.length < 5) continue;
    const ran = messages.findIndex((message) => String(message).includes("embedded-bench-run"));
    if (ran >= 0) queries = Math.max(queries, Number(messages[ran + 7] ?? 0) || 0);
    const head = String(messages[0]);
    if (head === "embedded-bench-shown") {
      shown.push(
        `${String(messages[1])}: ${String(messages[2])} ${String(messages[3])} ${String(messages[4])}`,
      );
      continue;
    }
    if (!head.includes("embedded-bench-call") && !head.includes("embedded-bench-run")) continue;
    const args = Number(messages[3]);
    const result = Number(messages[4]);
    if (result < 0) threw += 1;
    else tails += Number(messages[5] ?? 0);
    sizes.push([args, Math.max(0, result)]);
  }
  return { sizes, tails, threw, shown, queries };
};

const name = (event: Record<string, unknown>): string => {
  const { componentPath, identifier } = event;
  const id = typeof identifier === "string" ? identifier.replace(/\.js:/, ":") : "?";
  return typeof componentPath === "string" && componentPath !== "" ? `${componentPath}/${id}` : id;
};

const grant = makeFunctionReference<"mutation">("fieldlog:grant");
const tailed = makeFunctionReference<"query">("fieldlog:tail");

export interface Tailed {
  readonly rows: readonly { readonly row: ArrayBuffer; readonly refused?: true }[];
  readonly cursor: unknown;
  readonly more: boolean;
}

const number = (value: unknown): number => (typeof value === "number" ? value : 0);

export class Author {
  readonly replicaId: string;
  readonly writer: Writer;
  fold: Fold;
  readonly flipped = new Set<string>();
  readonly dots: string[] = [];
  counter = 0;
  clock = 1;
  run = "";
  acked = -1;
  #cursor: unknown = null;
  readonly #spelled = new Spelled();
  #mutationTime = 1_000_000;

  constructor(
    private readonly gate: Pick<FieldLog, "hosted" | "url" | "epoch">,
    readonly id: string,
    public cap: string | undefined,
    readonly table = TABLE,
    readonly field = FIELD,
    readonly kind: Kind = { kind: "text" },
    private readonly partition = EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
    public upTo?: bigint,
    private readonly opener?: () => Promise<{
      cap?: string | undefined;
      upTo?: bigint | undefined;
    }>,
    replicaId = randomBytes(16).toString("hex"),
  ) {
    this.replicaId = replicaId;
    this.writer = Writer.replica(replicaId);
    this.fold = new Fold(kind, Fold.TOP);
  }

  get ref(): string {
    return Lineage.ref(this.table, this.id, this.field);
  }

  async grant(): Promise<void> {
    const { cap, upTo } = await (this.opener?.() ??
      (this.gate.hosted.mutation(grant, { field: this.ref }) as Promise<{
        cap?: string;
        upTo?: bigint;
      }>));
    this.cap = cap;
    this.upTo = upTo;
  }

  async tail(cursor: unknown): Promise<Tailed | undefined> {
    const answer = (await this.gate.hosted.query(tailed, {
      field: this.ref,
      cursor,
      ...(this.upTo === undefined ? {} : { upTo: this.upTo }),
    })) as Tailed | null;
    return answer ?? undefined;
  }

  async catchUp(): Promise<void> {
    await this.grant();
    if (this.cap === undefined) return;
    for (;;) {
      const tail = await this.tail(this.#cursor);
      if (tail === undefined) return;
      const decoded = tail.rows.map((held) => {
        const row = this.#spelled.read(new Uint8Array(held.row));
        if (row === undefined) throw new Error("the log fed a row whose base the author lacks");
        return { row, refused: held.refused === true };
      });
      for (const { row, refused } of [...decoded].reverse()) {
        if (!refused) continue;
        this.flipped.add(`${row.writer.hex}:${row.counter}`);
        if (this.fold.pending(row.writer, row.counter)) this.fold.remove(row.writer, row.counter);
        else if (this.fold.holds(row.writer, row.counter))
          throw new Error("the log refused a row the device holds settled");
      }
      for (const { row } of decoded) this.dots.push(`${row.writer.hex}:${row.counter}`);
      for (const { row, refused } of decoded)
        if (refused) this.fold.spend(row.writer, row.counter);
        else if (this.fold.pending(row.writer, row.counter))
          this.fold.settle(row.writer, row.counter, row.stamp);
        else if (!this.fold.holds(row.writer, row.counter)) this.fold.apply(row);
      this.#cursor = tail.cursor;
      if (!tail.more) return;
    }
  }

  get value(): Value {
    return this.fold.value(undefined);
  }

  /** The text's scalars, a rich text's without its marks. */
  get text(): string {
    const value = this.value;
    if (typeof value === "string") return value;
    const text = record(value)?.text;
    return typeof text === "string" ? text : "";
  }

  /** The note mutation that writes this author's field whole, and its arguments. */
  #note(run: string | undefined): readonly [string, Record<string, unknown>] {
    const typed = decodeTyped(this.field);
    if (typed === undefined) throw new Error(`no note mutation writes ${this.field}`);
    const { set, run: setRun } = TYPED[typed];
    return run === undefined
      ? [set, { id: this.id, [typed]: this.value }]
      : [setRun, { id: this.id, [typed]: this.value, run }];
  }

  record(
    functionName: string,
    args: (written: string) => Record<string, unknown>,
    author: (frontier: ReturnType<Fold["frontier"]>, counter: number, clock: number) => Op[],
    frontier = this.fold.frontier(),
  ): Record<string, unknown> {
    const counter = this.counter;
    const clock = this.clock;
    const ops = author(frontier, counter + 1, clock);
    this.counter = counter + 1;
    const written = this.text;
    const minted = ops.reduce((sum, op) => sum + Ops.minted(op), 0);
    this.clock += minted;
    const encoded = new Row(this.writer, counter + 1, PENDING, frontier, ops).encode();
    this.#mutationTime += 1;
    return {
      functionName,
      args: args(written),
      counter,
      clock,
      minted,
      fields: [
        {
          table: this.table,
          rowId: this.id,
          field: this.field,
          row: encoded.slice().buffer,
        },
      ],
      logicalFingerprint: String(counter),
      mutationTime: this.#mutationTime,
      randomSeed: `seed-${counter}`,
      inserts: [],
      schedules: [],
      uploads: [],
      files: [],
      revisionCheckpoints: [],
    };
  }

  put(written: Value): Record<string, unknown> {
    return this.record(
      "kinds:put",
      () => ({ id: this.id, field: this.field, value: written }),
      (frontier, counter, clock) =>
        this.fold.write(frontier, [this.writer, counter], [this.writer, clock], written),
    );
  }

  /** `written` as the field's whole value: a rich text's with no marks. */
  whole(written: string, run?: string): Record<string, unknown> {
    const value: Value = this.kind.kind === "rich" ? { text: written, marks: [] } : written;
    return this.record(
      this.#note(run)[0],
      () => this.#note(run)[1],
      (frontier, counter, clock) =>
        this.fold.write(frontier, [this.writer, counter], [this.writer, clock], value),
    );
  }

  edits(edits: readonly Edit[], run?: string): Record<string, unknown> {
    return this.record(
      this.#note(run)[0],
      () => this.#note(run)[1],
      (frontier, counter, clock) =>
        this.fold.author(frontier, [this.writer, counter], [this.writer, clock], edits),
    );
  }

  batch(records: readonly Record<string, unknown>[], acked = this.acked) {
    return {
      request: {
        kind: "batch",
        deployment: this.gate.url,
        epoch: this.gate.epoch,
        partition: this.partition,
        replicaId: this.replicaId,
        replicaRoot: this.replicaId,
        runtime: RUNTIME,
        acked,
        records,
      },
    };
  }

  /** A writer's rows and bare counters go in counter order, each once ready. */
  #carried({ carried = [], spent = [] }: NonNullable<Answer["fields"]>[number]): void {
    const held = [
      ...carried.map((bytes) => {
        const row = Row.decode(new Uint8Array(bytes));
        return { writer: row.writer, counter: row.counter, row };
      }),
      ...spent.map(({ writer, counter }) => ({
        writer: new Writer(new Uint8Array(writer)),
        counter,
        row: undefined,
      })),
    ].sort((a, b) => a.counter - b.counter);
    while (held.length > 0) {
      const at = held.findIndex(
        ({ row, writer, counter }) =>
          !held.some((other) => other.writer.hex === writer.hex && other.counter < counter) &&
          (row === undefined || this.fold.ready(row)),
      );
      const [next] = at === -1 ? [] : held.splice(at, 1);
      if (next === undefined) return;
      if (next.row === undefined) this.fold.spend(next.writer, next.counter);
      else if (!this.fold.holds(next.writer, next.counter)) this.fold.hold(next.row);
    }
  }

  async send(records: readonly Record<string, unknown>[]): Promise<Answer[]> {
    const answers: Answer[] = [];
    while (answers.length < records.length) {
      const { answers: part } = (await this.gate.hosted.mutation(
        push,
        this.batch(records.slice(answers.length)),
      )) as { answers: Answer[] };
      if (part.length === 0) break;
      answers.push(...part);
      for (const answer of part) this.acked = Math.max(this.acked, answer.readyThrough);
    }
    for (const answer of answers) this.acked = Math.max(this.acked, answer.readyThrough);
    for (const [at, answer] of [...answers.entries()].reverse()) {
      if (answer.outcome === "merge") continue;
      this.fold.remove(this.writer, Number(records[at]?.counter ?? 0) + 1);
    }
    for (const answer of answers) {
      const named = answer.fields?.find(({ field }) => field === this.ref);
      if (named === undefined) continue;
      this.#carried(named);
      if (answer.outcome === "merge" || named.row === undefined) continue;
      const row = Row.decode(new Uint8Array(named.row));
      if (this.fold.ready(row)) this.fold.hold(row);
    }
    return answers;
  }
}

/** {@link Rendered}, {@link Cursor}, {@link Slice}, {@link Forced}, {@link Intervals}, {@link Bounded}, {@link Highest}, {@link Exit} */
export class FieldLog {
  readonly hosted: ConvexHttpClient;
  epoch: string | null = null;
  readonly failures: string[] = [];
  readonly known: string[] = [];
  readonly #marks: Marks;
  #runs = 0;
  readonly #tag = randomBytes(4).toString("hex");

  constructor(
    readonly url: string,
    log: string,
  ) {
    this.hosted = new ConvexHttpClient(url);
    this.#marks = new Marks(log);
  }

  static async run(url: string, log: string): Promise<boolean> {
    const gate = new FieldLog(url, log);
    await gate.hosted.mutation(push, { request: { kind: "reset", runtime: RUNTIME } });
    const { epoch } = (await gate.hosted.query(pull, {
      request: { kind: "identity", contractIds: [CURRENT_WIRE_CONTRACT_ID] },
    })) as { epoch?: { id: string } | null };
    gate.epoch = epoch?.id ?? null;
    for (const [label, section] of [
      ["item 6: a nested mutation's failures", () => gate.probes()],
      ["reads per change", () => gate.changes()],
      ["H1: one push past a slice", () => gate.slicePast()],
      ["H2: deferred and row-writing, all orders, settle held", () => gate.orders()],
      ["H3: a slice cut at a record that inserts and deletes", () => gate.cuts()],
      ["H5: a fold at each limit", () => gate.limits()],
      ["M5: 256 commands at both ends, a range delete in the tail", () => gate.intervals()],
      ["M1: ids read on pushes, documents per record", () => gate.ids()],
      ["M3: two writers of one field, concurrent, behind each other", () => gate.exits()],
      ["item 9: a Head and a refused row", () => gate.heads()],
      ["every kind, two writers", () => gate.kinds()],
      ["H4: a push's cost at a tail of 500", () => gate.tail()],
      ["authorization: another identity, a forged or stale capability", () => FieldAuth.run(gate)],
      ...FieldFinish.sections(gate),
      ["load 17: many fields beside an application's jobs", () => new FieldLoad(gate).many()],
      ["load 18: a fold against a hot row", () => new FieldLoad(gate).hot()],
      ["load 19: exhaustions by rep against plain", () => new FieldLoad(gate).exhaustions()],
      ["load 20: job documents per keystroke", () => new FieldLoad(gate).jobs()],
      [
        "load 17 rich: many rich texts beside an application's jobs",
        () => new FieldLoad(gate, "body").many(),
      ],
      ["load 18 rich: a fold against a hot row", () => new FieldLoad(gate, "body").hot()],
      [
        "load 19 rich: exhaustions by rep against plain",
        () => new FieldLoad(gate, "body").exhaustions(),
      ],
      ["load 20 rich: job documents per keystroke", () => new FieldLoad(gate, "body").jobs()],
      ...FieldReview.sections(gate),
      ...FieldGates.sections(gate),
      ...FieldHeads.sections(gate),
      ...FieldBorn.sections(gate),
      ...FieldSeed.sections(gate),
      ...FieldCut.sections(gate),
    ] as const) {
      if (!(process.env.FIELDLOG_ONLY ?? "").split("|").some((only) => label.includes(only)))
        continue;
      FieldLog.print(`\n== ${label}`);
      try {
        await section();
      } catch (error) {
        gate.fail(
          `${label}: ${error instanceof Error ? (error.stack ?? error.message) : String(error)}`,
        );
      }
    }
    FieldLog.print(`\n${gate.failures.length} failed`);
    for (const failure of gate.failures) FieldLog.print(`  FAILED ${failure}`);
    FieldLog.print(`${gate.known.length} known red`);
    for (const red of gate.known) FieldLog.print(`  KNOWN RED ${red}`);
    return gate.failures.length === 0;
  }

  static print(this: void, line: string): void {
    process.stdout.write(`${line}\n`);
  }

  fail(what: string): void {
    this.failures.push(what);
    FieldLog.print(`  FAILED ${what}`);
  }

  check(holds: boolean, what: string): void {
    if (!holds) this.fail(what);
  }

  red(lane: string, holds: boolean, what: string): void {
    if (holds) return;
    this.known.push(`(${lane}) ${what}`);
    FieldLog.print(`  KNOWN RED (${lane}) ${what}`);
  }

  /** {@link Cursor} */
  async behind(author: Author): Promise<boolean> {
    try {
      await this.hosted.mutation(lagging, { field: author.ref, kind: author.kind });
    } catch (error) {
      if (error instanceof ConvexError) return record(error.data)?.behind === true;
      throw error;
    }
    throw new Error("the lagging probe committed");
  }

  /** {@link Cursor}, {@link Rendered} */
  async converged(author: Author, label: string): Promise<void> {
    if (await this.behind(author)) {
      const held = (await this.hosted.query(control, { field: author.ref })) as {
        failure?: string;
      } | null;
      this.fail(`${label}: a row waits in the log past the field's cursor: ${held?.failure}`);
    }
    const whole = new Author(this, author.id, undefined, author.table, author.field, author.kind);
    await whole.catchUp();
    const held = (await this.hosted.query(row, { id: author.id })) as Record<
      string,
      unknown
    > | null;
    const shown = held?.[author.field];
    this.check(
      shown !== undefined && canonicalJson(shown) === canonicalJson(whole.value),
      `${label}: the row holds ${canonicalJson(shown ?? null).length} bytes, the whole log folds to ${canonicalJson(whole.value).length}`,
    );
  }

  #run(label: string): string {
    this.#runs += 1;
    return `${label}-${this.#tag}-${this.#runs}`;
  }

  async idle(): Promise<void> {
    for (;;) {
      if ((await this.busy()) === 0) return;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  }

  /** The settles pending or running, counted a page of scheduled jobs at a time. */
  async busy(): Promise<number> {
    let count = 0;
    for (let cursor: string | null = null; ;) {
      const page = (await this.hosted.query(busy, {
        since: 0,
        paginationOpts: { numItems: 1024, cursor },
      })) as { count: number; continueCursor: string; isDone: boolean };
      count += page.count;
      if (page.isDone) return count;
      cursor = page.continueCursor;
    }
  }

  async traced(work: () => Promise<void>, own = false): Promise<Record<string, unknown>[]> {
    const since = await this.#marks.fence(this.hosted);
    await work();
    await this.idle();
    const until = await this.#marks.fence(this.hosted);
    return this.#marks.lines(since).filter((event) => {
      const id = name(event);
      return (
        Number(event.timestamp) <= until &&
        !id.startsWith("sequencer:mark") &&
        (own || !id.startsWith("fieldlog:"))
      );
    });
  }

  async spent(work: () => Promise<void>): Promise<Map<string, Spent>> {
    return FieldLog.tally(await this.traced(work));
  }

  static tally(this: void, events: readonly Record<string, unknown>[]): Map<string, Spent> {
    const out = new Map<string, Spent>();
    for (const event of events) {
      const id = name(event);
      const usage =
        typeof event.usageStats === "object" && event.usageStats !== null
          ? (event.usageStats as Record<string, unknown>)
          : {};
      const held = out.get(id) ?? {
        runs: 0,
        documents: 0,
        bytes: 0,
        writes: 0,
        occ: 0,
        seconds: 0,
        conflicted: new Set<string>(),
        arguments: 0,
        calls: 0,
        tails: 0,
        results: 0,
        largest: 0,
        threw: 0,
        shown: [],
        queries: 0,
      };
      const { sizes, tails, threw, shown, queries } = crossed(event);
      held.queries += queries;
      held.shown.push(...shown);
      held.tails += tails;
      held.calls += sizes.length;
      for (const [args = 0, result = 0] of sizes) {
        held.arguments += args;
        held.results += result;
        held.largest = Math.max(held.largest, args, result);
      }
      held.threw += threw;
      held.runs += 1;
      held.documents += number(usage.databaseReadDocuments);
      held.bytes += number(usage.databaseReadBytes);
      held.writes += number(usage.databaseWriteDocuments);
      held.seconds += number(event.executionTime);
      if (typeof event.occInfo === "object" && event.occInfo !== null) {
        held.occ += 1;
        const table = (event.occInfo as { tableName?: unknown }).tableName;
        held.conflicted.add(typeof table === "string" ? table : "null");
      }
      out.set(id, held);
    }
    return out;
  }

  static table(spent: ReadonlyMap<string, Spent>): void {
    const rows = [...spent].sort(([a], [b]) => (a < b ? -1 : 1));
    for (const [id, { runs, documents, bytes, writes, occ, conflicted }] of rows)
      FieldLog.print(
        `  ${id.padEnd(46)} runs ${String(runs).padStart(4)}  docs ${String(documents).padStart(6)}  bytes ${String(bytes).padStart(9)}  writes ${String(writes).padStart(5)}${occ > 0 ? `  occ ${occ} on ${[...conflicted].join(",")}` : ""}`,
      );
  }

  static reads(spent: ReadonlyMap<string, Spent>): number {
    let total = 0;
    for (const [id, { documents }] of spent)
      if (!id.includes("/") && !id.startsWith("_embedded")) total += documents;
    return total;
  }

  async #notes(count: number, run: string): Promise<string[]> {
    const ids: string[] = [];
    for (let at = 0; at < count; at += SEED_STEP) {
      const made = await this.hosted.mutation(seedNotes, {
        run,
        count: Math.min(SEED_STEP, count - at),
      });
      ids.push(...(made as string[]));
    }
    await this.idle();
    return ids;
  }

  async #open(
    run: string,
    count: number,
    typed: Typed = FIELD,
  ): Promise<{ caps: Map<string, string>; spent: number }> {
    const caps = new Map<string, string>();
    let spent = 0;
    const map = await this.spent(async () => {
      const answer = (await this.hosted.query(pull, {
        request: {
          kind: "open",
          runtime: RUNTIME,
          functionName: "notes:titled",
          args: { run, paginationOpts: { numItems: count, cursor: null } },
        },
      })) as { pages: Page[] };
      for (const page of answer.pages)
        for (const change of page.changes ?? [])
          for (const { field, cap } of change.caps ?? [])
            if (field === typed) caps.set(change.rowId, cap);
    });
    spent = FieldLog.reads(map);
    return { caps, spent };
  }

  async #rows(run: string, count: number): Promise<Map<string, Spent>> {
    const { spans } = (await this.hosted.query(pull, {
      request: {
        kind: "open",
        runtime: RUNTIME,
        functionName: "notes:titled",
        args: { run, paginationOpts: { numItems: count, cursor: null } },
      },
    })) as { spans: ({ dirty: boolean } & Record<string, unknown>)[] };
    const held = spans[0];
    if (held === undefined) throw new Error("no page opened");
    const { dirty: _dirty, ...span } = held;
    const request = { kind: "rows", runtime: RUNTIME, ...span };
    const first = (await this.hosted.query(pull, {
      request: { ...request, known: new ArrayBuffer(0) },
    })) as { fingerprints: ArrayBuffer };
    return await this.spent(async () => {
      await this.hosted.query(pull, { request: { ...request, known: first.fingerprints } });
    });
  }

  /** A held page's span run again after `work`: what its one changed row costs the device. */
  async rerun(
    run: string,
    work: () => Promise<void>,
  ): Promise<{ spent: Map<string, Spent>; bytes: number }> {
    const { spans } = (await this.hosted.query(pull, {
      request: {
        kind: "open",
        runtime: RUNTIME,
        functionName: "notes:titled",
        args: { run, paginationOpts: { numItems: 1, cursor: null } },
      },
    })) as { spans: ({ dirty: boolean } & Record<string, unknown>)[] };
    const held = spans[0];
    if (held === undefined) throw new Error("no page opened");
    const { dirty: _dirty, ...span } = held;
    const request = { kind: "rows", runtime: RUNTIME, ...span };
    const first = (await this.hosted.query(pull, {
      request: { ...request, known: new ArrayBuffer(0) },
    })) as { fingerprints: ArrayBuffer };
    await work();
    let bytes = 0;
    const spent = await this.spent(async () => {
      const answer: unknown = await this.hosted.query(pull, {
        request: { ...request, known: first.fingerprints },
      });
      bytes = JSON.stringify(answer, (_key, value: unknown) =>
        typeof value === "bigint" ? String(value) : value,
      ).length;
    });
    return { spent, bytes };
  }

  async note(field: Typed = FIELD): Promise<Author> {
    const run = this.#run("note");
    const [id] = await this.#notes(1, run);
    if (id === undefined) throw new Error("no note seeded");
    const { caps } = await this.#open(run, 1, field);
    const author = new Author(this, id, caps.get(id), TABLE, field, TYPED[field].kind);
    author.run = run;
    await author.catchUp();
    return author;
  }

  async #same(author: Author, label: string): Promise<void> {
    await this.idle();
    this.check(
      !(await this.behind(author)),
      `${label}: a row waits in the log past the field's cursor`,
    );
    const held = (await this.hosted.query(row, { id: author.id })) as { plain?: string } | null;
    await author.catchUp();
    const want = author.text;
    this.check(
      held?.plain === want,
      `${label}: the row holds ${held?.plain?.length} scalars (${held?.plain?.slice(0, 24)}...), the state ${want.length} (${want.slice(0, 24)}...)`,
    );
  }

  async probes(): Promise<void> {
    for (const [how, limited] of [
      ["throw", false],
      ["document", false],
      ["documents", false],
      ["documents", true],
      ["bytes", false],
      ["reads", true],
      ["time", false],
    ] as const) {
      const run = this.#run(`probe-${how}`);
      let outcome: string;
      try {
        const caught = await this.hosted.mutation(probe, {
          how,
          run,
          ...(limited ? { limited: true } : {}),
        });
        const left = (await this.hosted.query(probed, { run })) as number[][];
        const markers = left.map(([n]) => n).join(",");
        outcome = `caught: ${String(caught)} | rows left: [${markers}]`;
      } catch (error) {
        outcome = `NOT caught, the whole call failed: ${error instanceof Error ? error.message.slice(0, 180) : String(error)}`;
      }
      FieldLog.print(`  ${how}${limited ? " (transactionLimits 16 writes)" : ""}: ${outcome}`);
    }
  }

  async changes(): Promise<void> {
    for (const count of [64, 640]) {
      const run = this.#run(`changes-${count}`);
      const ids = await this.#notes(count, run);
      const { caps, spent } = await this.#open(run, count);
      FieldLog.print(`\n  ${count} rows: open of notes:titled reads ${spent} documents`);
      const id = ids[Math.floor(count / 2)];
      if (id === undefined) throw new Error("no note");
      const author = new Author(this, id, caps.get(id));
      await author.catchUp();
      await author.send([author.whole("warm up")]);
      await this.idle();
      const record = author.whole("warm up, a collaborative edit");
      const edit = await this.spent(async () => {
        await author.send([record]);
      });
      FieldLog.print(`  ${count} rows: one collaborative edit, its push and its settle`);
      FieldLog.table(edit);
      const fed = await this.spent(async () => {
        await author.catchUp();
      });
      FieldLog.print(`  ${count} rows: the feed a holder of the field reads for it`);
      FieldLog.table(fed);
      const watchRun = this.#run(`watch-${count}`);
      for (let at = 0; at < count; at += SEED_STEP)
        await this.hosted.mutation(seedWatch, {
          run: watchRun,
          count: Math.min(SEED_STEP, count - at),
          bytes: 16,
          from: at,
        });
      await this.idle();
      const plain = await this.spent(async () => {
        await this.hosted.mutation(bumpWatch, { run: watchRun, n: count >> 1, body: "edited" });
      });
      FieldLog.print(
        `  ${count} rows: one plain string edit by a hosted run of a replicated mutation`,
      );
      FieldLog.table(plain);
      const replica = new Author(this, id, undefined);
      const pushedPlain = await this.spent(async () => {
        const [answer] = await replica.send([
          {
            functionName: "watch:bump",
            args: { run: watchRun, n: count >> 1, body: "pushed" },
            counter: 0,
            clock: 1,
            minted: 0,
            fields: [],
            logicalFingerprint: "0",
            mutationTime: 1,
            randomSeed: "seed",
            inserts: [],
            schedules: [],
            uploads: [],
            files: [],
            revisionCheckpoints: [],
          },
        ]);
        this.check(answer?.outcome === "none", `a plain record answered ${answer?.outcome}`);
      });
      FieldLog.print(`  ${count} rows: one plain string edit a device pushes`);
      FieldLog.table(pushedPlain);
      const page = await this.#rows(run, count);
      FieldLog.print(`  ${count} rows: the standing read of the page that holds the change`);
      FieldLog.table(page);
      const controlRun = this.#run(`control-${count}`);
      await this.hosted.mutation(seedPlain, { run: controlRun, count, bytes: 16 });
      const control = await this.spent(async () => {
        await this.hosted.mutation(bumpPlain, { run: controlRun, n: 0, body: "edited" });
        await this.hosted.query(rowsPlain, {
          run: controlRun,
          paginationOpts: { numItems: count, cursor: null },
        });
      });
      FieldLog.print(`  ${count} rows: true plain Convex: one edit and one reread`);
      FieldLog.table(control);
    }
  }

  async slicePast(): Promise<void> {
    const author = await this.note();
    const count = 8;
    const records: Record<string, unknown>[] = [];
    for (let at = 0; at < count; at += 1)
      records.push(author.whole(String.fromCharCode(0x41 + at).repeat(400_000)));
    const spent = await this.spent(async () => {
      const answers = await author.send(records);
      this.check(
        answers.every(({ outcome }) => outcome === "merge"),
        `H1 outcomes ${answers.map(({ outcome }) => outcome).join(",")}`,
      );
    });
    FieldLog.table(spent);
    const settles = spent.get("_embedded/transport/_settle:run")?.runs ?? 0;
    FieldLog.print(
      `  ${count} records of 400,000 scalars each, 3.2 MB of rows: ${settles} settle runs`,
    );
    this.check(settles >= 2, `H1 the fold took ${settles} runs, one slice would be past its bound`);
    await this.#same(author, "H1 row against state");
    const next = await author.send([
      author.edits([
        { path: [], change: { kind: "insert", rank: 0, text: "after the large push" } },
      ]),
    ]);
    this.check(next[0]?.outcome === "merge", `H1 the next push answered ${next[0]?.outcome}`);
    await this.#same(author, "H1 the next push");
  }

  async orders(): Promise<void> {
    let taken = 0;
    for (let shape = 0; shape < 16; shape += 1) {
      const together = shape >= 8;
      const kinds = [shape & 1, shape & 2, shape & 4].map((bit) => bit !== 0);
      const author = await this.note();
      const job: unknown = await this.hosted.mutation(hold, { field: author.ref });
      const { term } = ((await this.hosted.query(control, { field: author.ref })) as {
        term: number;
      } | null) ?? { term: 0 };
      let rendered: string | undefined;
      const records: Record<string, unknown>[] = [];
      for (const [at, writes] of kinds.entries()) {
        const value = `value ${shape} ${at}`;
        const record = author.whole(value, writes ? "ordered" : undefined);
        if (writes) rendered = value;
        if (together) records.push(record);
        else {
          const [answer] = await author.send([record]);
          this.check(answer?.outcome === "merge", `H2 ${shape}.${at} answered ${answer?.outcome}`);
        }
      }
      if (together) {
        const answers = await author.send(records);
        this.check(
          answers.every(({ outcome }) => outcome === "merge"),
          `H2 ${shape} answered ${answers.map(({ outcome }) => outcome).join(",")}`,
        );
      }
      const held = (await this.hosted.query(row, { id: author.id })) as { plain?: string } | null;
      const now = ((await this.hosted.query(control, { field: author.ref })) as {
        term: number;
      } | null) ?? { term: 0 };
      if (now.term !== term) taken += 1;
      this.check(
        now.term !== term || held?.plain === (rendered ?? ""),
        `H2 ${shape} held: the row holds "${held?.plain}", the last row-writing record wrote "${rendered}"`,
      );
      await this.hosted.mutation(release, {
        job,
        table: TABLE,
        rowId: author.id,
        field: FIELD,
        ref: author.ref,
      });
      await this.#same(author, `H2 ${shape} released`);
    }
    FieldLog.print(
      `  8 orders of 3 records, each one call and three calls: row against state; a wake's stale view took over ${taken} of the 16 holds`,
    );
  }

  async cuts(): Promise<void> {
    for (const before of [2046, 2047, 2048]) {
      const author = await this.note();
      const job: unknown = await this.hosted.mutation(hold, { field: author.ref });
      const base = "0123456789abcdefghijklmnopqrstuvwxyz".repeat(50);
      await author.send([author.whole(base)]);
      let left = before - 2;
      while (left > 0) {
        const take = Math.min(RECORD_COMMANDS, left);
        const edits: Edit[] = [];
        for (let at = 0; at < take; at += 1)
          edits.push({ path: [], change: { kind: "insert", rank: at * 2, text: "." } });
        await author.send([author.edits(edits)]);
        left -= take;
      }
      const edits: Edit[] = [
        { path: [], change: { kind: "insert", rank: 10, text: "<first run>" } },
        { path: [], change: { kind: "delete", rank: 40, len: 20 } },
        { path: [], change: { kind: "insert", rank: 400, text: "<second run>" } },
      ];
      await author.send([author.edits(edits)]);
      await author.send([author.whole(`${author.text}!`)]);
      const spent = await this.spent(async () => {
        await this.hosted.mutation(release, {
          job,
          table: TABLE,
          rowId: author.id,
          field: FIELD,
          ref: author.ref,
        });
      });
      const settles = spent.get("_embedded/transport/_settle:run")?.runs ?? 0;
      FieldLog.print(`  ${before} commands before the record: ${settles} settle runs`);
      await this.#same(author, `H3 cut at ${before}`);
    }
  }

  async limits(): Promise<void> {
    const refused = (answer: Answer | undefined): boolean =>
      answer?.error?.refusal === "limitExceeded";
    const author = await this.note();
    const at256: Edit[] = [];
    for (let at = 0; at < RECORD_COMMANDS; at += 1)
      at256.push({ path: [], change: { kind: "insert", rank: at, text: "x" } });
    const fits = await author.send([author.edits(at256)]);
    this.check(fits[0]?.outcome === "merge", `H5 256 commands answered ${fits[0]?.outcome}`);
    await this.#same(author, "H5 256 commands");
    const past = [...at256, { path: [], change: { kind: "insert", rank: 0, text: "y" } } as const];
    const over = await author.send([author.edits(past)]);
    this.check(refused(over[0]), `H5 257 commands answered ${JSON.stringify(over[0])}`);
    await this.#same(author, "H5 257 commands wrote nothing");
    const value = "v".repeat(VALUE_BYTES);
    const whole = await author.send([author.whole(value)]);
    this.check(
      whole[0]?.outcome === "merge",
      `H5 1 MiB answered ${whole[0]?.outcome} ${JSON.stringify(whole[0]?.error)}`,
    );
    await this.#same(author, "H5 1 MiB");
    const big = await author.send([
      author.edits([{ path: [], change: { kind: "insert", rank: 0, text: "w".repeat(4096) } }]),
    ]);
    this.check(refused(big[0]), `H5 past 1 MiB answered ${JSON.stringify(big[0])}`);
    await this.#same(author, "H5 past 1 MiB wrote nothing");
    const after = await author.send([author.whole("short")]);
    this.check(after[0]?.outcome === "merge", `H5 the next record answered ${after[0]?.outcome}`);
    await this.#same(author, "H5 after the refusals");
    FieldLog.print(
      `  256 commands merge, 257 refused; ${VALUE_BYTES} scalars merge, past 1 MiB refused; each row equals state`,
    );
  }

  async intervals(): Promise<void> {
    const author = await this.note();
    const base = "abcdefghij".repeat(30_000);
    await author.send([author.whole(base)]);
    await this.idle();
    const edits: Edit[] = [];
    for (let at = 0; at < RECORD_COMMANDS / 2; at += 1)
      edits.push({ path: [], change: { kind: "insert", rank: at * 2, text: "<" } });
    for (let at = 0; at < RECORD_COMMANDS / 2; at += 1)
      edits.push({
        path: [],
        change: { kind: "insert", rank: 299_000 + at * 2 + RECORD_COMMANDS / 2, text: ">" },
      });
    const record = author.edits(edits);
    const ends = await this.spent(async () => {
      const [answer] = await author.send([record]);
      this.check(answer?.outcome === "merge", `M5 ends answered ${answer?.outcome}`);
    });
    FieldLog.print("  256 commands at both ends of 300,000 scalars");
    FieldLog.table(ends);
    await this.#same(author, "M5 both ends");
    const job: unknown = await this.hosted.mutation(hold, { field: author.ref });
    await author.send([
      author.edits([{ path: [], change: { kind: "delete", rank: 1_000, len: 250_000 } }]),
    ]);
    const typed = author.whole(`${author.text}.`, "ranged");
    const under = await this.spent(async () => {
      const [answer] = await author.send([typed]);
      this.check(answer?.outcome === "merge", `M5 under the delete answered ${answer?.outcome}`);
    });
    FieldLog.print("  a row-writing push over a 250,000-scalar delete in the tail");
    FieldLog.table(under);
    await this.hosted.mutation(release, {
      job,
      table: TABLE,
      rowId: author.id,
      field: FIELD,
      ref: author.ref,
    });
    await this.#same(author, "M5 range delete in the tail");
  }

  async ids(): Promise<void> {
    const author = await this.note();
    let text = "";
    await this.idle();
    for (const [label, count] of [
      ["1 record a push", 1],
      ["8 records a push", 8],
      ["64 records a push", 64],
    ] as const) {
      const records: Record<string, unknown>[] = [];
      for (let at = 0; at < count; at += 1) {
        text += "t";
        records.push(author.whole(text));
      }
      const spent = await this.spent(async () => {
        await author.send(records);
      });
      FieldLog.print(
        `  ${label}: ${FieldLog.reads(spent)} documents read by the top functions, ${spent.get("embedded/fields:view")?.documents ?? 0} by views`,
      );
      FieldLog.table(spent);
    }
    await this.#same(author, "M1 typed");
  }

  async exits(): Promise<void> {
    const first = await this.note();
    const second = new Author(this, first.id, first.cap);
    await second.catchUp();
    const types = (author: Author, text: string): Record<string, unknown> =>
      author.record(
        "notes:type",
        () => ({ id: author.id, text, plain: true }),
        (frontier, counter, clock) =>
          author.fold.write(
            frontier,
            [author.writer, counter],
            [author.writer, clock],
            `${author.text}${text}`,
          ),
      );
    let merged = 0;
    let answered = 0;
    const spent = await this.spent(async () => {
      const typing = async (author: Author, text: string, feedEvery: number): Promise<void> => {
        for (let at = 0; at < 30; at += 1) {
          const answers = await author.send([types(author, text)]);
          answered += answers.length;
          merged += answers.filter(({ outcome }) => outcome === "merge").length;
          if (at % feedEvery === 0) await author.catchUp();
        }
      };
      await Promise.all([typing(first, "a", 4), typing(second, "b", 7)]);
    });
    FieldLog.table(spent);
    const settle = spent.get("_embedded/transport/_settle:run");
    const occ = [...spent.values()].reduce((sum, { occ: held }) => sum + held, 0);
    FieldLog.print(
      `  60 pushes of one field by two writers behind each other: ${merged} of ${answered} merged, ${settle?.runs ?? 0} settles, ${occ} conflicts`,
    );
    this.check(merged === answered, `M3 ${answered - merged} records did not merge`);
    await this.#same(first, "M3 first writer");
    await this.#same(second, "M3 second writer");
  }

  async heads(): Promise<void> {
    const author = await this.note();
    await author.send([author.whole("the row before")]);
    await this.idle();
    const other = author.record(
      "notes:set",
      () => ({ id: author.id, plain: "the deployment wrote this" }),
      (frontier, counter, clock) =>
        author.fold.write(
          frontier,
          [author.writer, counter],
          [author.writer, clock],
          "the device wrote this",
        ),
    );
    const [head] = await author.send([other]);
    this.check(head?.outcome === "head", `a differing write answered ${head?.outcome}`);
    await this.#same(author, "Head row against state");
    const held = (await this.hosted.query(row, { id: author.id })) as { plain?: string } | null;
    this.check(held?.plain === "the deployment wrote this", `Head: the row holds "${held?.plain}"`);
    const silent = author.record(
      "notes:flag",
      () => ({ run: this.#run("flag") }),
      (frontier, counter, clock) =>
        author.fold.write(
          frontier,
          [author.writer, counter],
          [author.writer, clock],
          "never written",
        ),
    );
    const [refused] = await author.send([silent]);
    FieldLog.print(
      `  a differing write: ${head?.outcome}; a row its run did not write: ${refused?.outcome}`,
    );
    this.check(
      refused?.fields?.some(({ row: standing }) => standing === undefined) === true,
      `a row the run did not write answered ${JSON.stringify(refused)}`,
    );
    await this.#same(author, "a refused row renders nothing");
  }

  async kinds(): Promise<void> {
    const declared = new Map(
      (
        schema.analysis.storeSchema.tables.find(({ name: table }) => table === "kinds")
          ?.mergeFields ?? []
      ).map((field) => [field.field, Kinds.of(field)] as const),
    );
    const cases: readonly (readonly [string, Value, Value, Value])[] = [
      ["text", "hello", "hello there", "he there"],
      [
        "rich",
        { text: "hello", marks: [] },
        { text: "hello there", marks: [{ from: 0, to: 5, key: "b", value: true }] },
        { text: "hello", marks: [] },
      ],
      ["count", 3, 8, 6],
      ["set", [1, 2], [2, 3], [3]],
      ["map", { a: 1 }, { a: 2, b: 3 }, { b: 3 }],
      [
        "nested",
        { list: [{ n: 1, v: 1 }], cell: "x", tree: [{ v: 1, children: [] }] },
        {
          list: [
            { n: 1, v: 1 },
            { n: 2, v: 2 },
          ],
          cell: "y",
          tree: [
            { v: 1, children: [] },
            { v: 2, children: [] },
          ],
        },
        { list: [{ n: 3, v: 3 }], cell: 7, tree: [{ v: 3, children: [] }] },
      ],
    ];
    const run = this.#run("kinds");
    const id = String(await this.hosted.mutation(seedKinds, { run }));
    await this.idle();
    const answer = (await this.hosted.query(pull, {
      request: {
        kind: "open",
        runtime: RUNTIME,
        functionName: "kinds:get",
        args: { run },
      },
    })) as { pages: Page[] };
    const caps = new Map<string, string>();
    for (const page of answer.pages)
      for (const change of page.changes ?? [])
        for (const { field, cap } of change.caps ?? []) caps.set(field, cap);
    for (const [field, base, one, two] of cases) {
      const kind = declared.get(field);
      if (kind === undefined) throw new Error(`no kind declared for ${field}`);
      const make = async (): Promise<Author> => {
        const author = new Author(this, id, caps.get(field), "kinds", field, kind);
        await author.catchUp();
        return author;
      };
      const first = await make();
      const second = await make();
      await first.send([first.put(base)]);
      await this.idle();
      await second.catchUp();
      const answers = (
        await Promise.all([first.send([first.put(one)]), second.send([second.put(two)])])
      ).flat();
      const outcomes = answers.map(({ outcome }) => outcome).join(",");
      this.check(
        answers.every(({ outcome }) => outcome === "merge"),
        `${field} answered ${outcomes}`,
      );
      await this.idle();
      await first.catchUp();
      await second.catchUp();
      const held = (await this.hosted.query(kindsRow, { id })) as Record<string, Value> | null;
      const rendered = canonicalJson(held?.[field]);
      const state = (author: Author): string => canonicalJson(author.fold.value(undefined));
      this.check(
        rendered === state(first) && rendered === state(second),
        `${field}: the row holds ${rendered}, the first state ${state(first)}, the second ${state(second)}`,
      );
      FieldLog.print(
        `  ${field}: ${outcomes}, the row and both writers hold ${rendered.slice(0, 80)}`,
      );
    }
  }

  async tail(): Promise<void> {
    const author = await this.note();
    const job: unknown = await this.hosted.mutation(hold, { field: author.ref });
    let text = "";
    const one = async (label: string): Promise<void> => {
      text += "t";
      const record = author.whole(text);
      const spent = await this.spent(async () => {
        await author.send([record]);
      });
      FieldLog.print(`  ${label}`);
      FieldLog.table(spent);
    };
    await one("a push at a tail of 0");
    for (let at = 0; at < 50; at += 1) {
      text += "t";
      await author.send([author.whole(text)]);
    }
    await one("a push at a tail of 51");
    for (let at = 0; at < 9; at += 1) {
      const records: Record<string, unknown>[] = [];
      for (let k = 0; k < 50; k += 1) {
        text += "t";
        records.push(author.whole(text));
      }
      await author.send(records);
    }
    await one("a push at a tail of 502");
    const spent = await this.spent(async () => {
      await this.hosted.mutation(release, {
        job,
        table: TABLE,
        rowId: author.id,
        field: FIELD,
        ref: author.ref,
      });
    });
    FieldLog.print("  the settle of that tail");
    FieldLog.table(spent);
    await this.#same(author, "H4 tail settled");
  }
}
