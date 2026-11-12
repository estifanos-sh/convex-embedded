import { randomBytes } from "node:crypto";

import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { Lineage } from "../../src/component/sequenced/lineage";
import { Domain } from "../../src/lib/domain";
import { canonicalJson, hashValue } from "../../src/lib/hash";
import { Limit } from "../../src/lib/limit";
import { Minted } from "../../src/lib/minted";
import { Kinds } from "../../src/server/kinds";
import { Settle } from "../../src/server/settle";
import type { Kind } from "../../src/sequence/schema";
import { Values } from "../../src/sequence/values";
import schema from "../linear/convex/schema";
import { Author, FieldLog } from "./fieldlog";
import type {
  Adopted,
  Dead,
  Hosted,
  Listed,
  Seeded,
  Settled,
  Shown,
  Snapshot,
  Stamped,
  Tail,
  Unplaced,
  Wedged,
} from "../../../../docs/spec/fields/log.yaml";
import type { Omitted } from "../../../../docs/spec/fields/kinds.yaml";
import type { Keyed } from "../../../../docs/spec/fields/conflicts.yaml";

const kindRow = makeFunctionReference<"query">("fieldlog:kind");
const row = makeFunctionReference<"query">("fieldlog:row");
const seedKinds = makeFunctionReference<"mutation">("kinds:seed");
const outside = makeFunctionReference<"mutation">("fieldlog:outside");
const outsideKind = makeFunctionReference<"mutation">("fieldlog:outsideKind");
const hold = makeFunctionReference<"mutation">("fieldlog:hold");
const release = makeFunctionReference<"mutation">("fieldlog:release");
const slow = makeFunctionReference<"mutation">("fieldlog:slow");
const digest = makeFunctionReference<"query">("fieldlog:digest");
const probe = makeFunctionReference<"mutation">("fieldlog:probe");
const grant = makeFunctionReference<"mutation">("fieldlog:grant");
const push = makeFunctionReference<"mutation">("embedded:push");
const putKind = makeFunctionReference<"mutation">("kinds:put");

/** About 250 ms of user time: twice a push's 100 ms start and round trip, a quarter of Convex's second. */
const SPINS = 75_000_000;
const BEGUN_MS = 100;
const RUNTIME = { schemaHash: "", moduleGraphHash: "", contractId: CURRENT_WIRE_CONTRACT_ID };

const print = (line: string): void => {
  process.stdout.write(`${line}\n`);
};

const kind = (named: string): Kind => {
  const field = schema.analysis.storeSchema.tables
    .find(({ name }) => name === "kinds")
    ?.mergeFields?.find(({ field }) => field === named);
  if (field === undefined) throw new Error(`no field ${named}`);
  return Kinds.of(field);
};

type Answered = Awaited<ReturnType<Author["send"]>>[number];

const items = (value: Value | undefined): number[] => {
  const { list } = (value ?? {}) as { list?: { n: number }[] };
  return (list ?? []).map(({ n }) => n);
};

const unminted = (value: Value | undefined): string =>
  canonicalJson(
    JSON.parse(JSON.stringify(value ?? null), (key, held) => (key === "_id" ? undefined : held)),
  );

export class FieldHeads {
  constructor(private readonly gate: FieldLog) {}

  static sections(gate: FieldLog): readonly (readonly [string, () => Promise<void>])[] {
    const heads = new FieldHeads(gate);
    return [
      ["heads behind: a Head behind a list's seed", () => heads.behind()],
      ["heads text: a Head beside a list, behind its seed", () => heads.beside()],
      ["heads adopted: an adopt, then a write naming nothing", () => heads.adopted()],
      ["heads doubled: an adopted list, then a write naming nothing", () => heads.doubled()],
      ["heads timed: a fold ended by Convex's user timeout", () => heads.timed()],
      ["heads first: a first write past a digest no row names", () => heads.first()],
      ["heads spelled: an open naming a value by either spelling", () => heads.spelled()],
      ["heads waiting: a shown row a settle has not passed", () => heads.waiting()],
      ["heads adopting: a hosted run over a row a plain write moved", () => heads.adopting()],
      ["heads tied: a record over a key a plain write set", () => heads.tied()],
      ["heads deferred: a Head over its writer's own deferred rows", () => heads.deferred()],
      ["heads emptied: a nested key a write omits", () => heads.emptied()],
      ["heads omitted: a nested key one writer omits, another empties", () => heads.omitted()],
      ["heads nested: a nested call's adopt, handed up", () => heads.nested()],
      ["heads unmoved: a rendering record its row stands past a fold", () => heads.unmoved()],
      ["heads stamped: an unmoved record on the snapshot a fold stamped", () => heads.stamped()],
      ["heads keyed: a Head reading rows a fold passed, before two records", () => heads.keyed()],
      ["heads handed: a Head over a deferred row, then a nested call", () => heads.handed()],
      ["heads counted: a push over its writer's rows a quiet fold passed", () => heads.counted()],
    ];
  }

  async #kinds(label: string, field: string): Promise<{ id: string; make: () => Promise<Author> }> {
    const { gate } = this;
    const id = String(await gate.hosted.mutation(seedKinds, { run: `${label}-${Date.now()}` }));
    await gate.idle();
    return {
      id,
      make: async () => {
        const author = new Author(gate, id, undefined, "kinds", field, kind(field));
        await author.catchUp();
        return author;
      },
    };
  }

  static #grown(author: Author, n: number): Value {
    const held = author.fold.value(undefined) as { list?: Value[] } | undefined;
    return { ...held, list: [...(held?.list ?? []), { n, v: n }] };
  }

  /** A write of `written` whose device run wrote another value, so its digest never matches. */
  static #differing(author: Author, written: Value): Record<string, unknown> {
    return author.record(
      "kinds:put",
      () => ({ id: author.id, field: author.field, value: written }),
      (frontier, counter, clock) =>
        author.fold.write(frontier, [author.writer, counter], [author.writer, clock], written),
      "a run the replay does not repeat",
    );
  }

  /** The slow folds a push's commit retried, each one whose transaction the push overlapped. */
  async #overlapped(work: () => Promise<void>): Promise<number> {
    const events = await this.gate.traced(work, true);
    const folds = events.filter(({ identifier }) => String(identifier).endsWith(":slow"));
    const retried = folds.filter(({ occInfo }) => occInfo !== null && occInfo !== undefined);
    const user = folds.map(({ userExecutionTime }) => Math.round(Number(userExecutionTime) * 1000));
    print(
      `  ${retried.length} of ${folds.length} fold attempts overlapped the push; user ms ${user.join(", ")}`,
    );
    return retried.length;
  }

  /** {@link Shown}: a fold on a snapshot under a record that left the row as it found it. */
  async unmoved(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    await a.send([a.whole("ab")]);
    await gate.idle();
    await a.catchUp();
    const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
    await a.send([a.whole("abc")]);
    const named = { table: "notes", rowId: a.id, field: "plain", ref: a.ref };
    let answer: Answered | undefined;
    const overlapped = await this.#overlapped(async () => {
      const fold = gate.hosted.mutation(slow, { ...named, spins: SPINS }, { skipQueue: true });
      await new Promise((resolve) => setTimeout(resolve, BEGUN_MS));
      [answer] = await a.send([a.whole("ab", a.run)]);
      await fold;
      await gate.hosted.mutation(release, { job, ...named });
    });
    gate.check(overlapped > 0, "unmoved: the push committed outside the fold's transaction");
    await a.catchUp();
    const held = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    gate.check(answer?.outcome === "merge", `unmoved: the record answered ${answer?.outcome}`);
    gate.check(held?.plain === "ab", `unmoved: the row holds ${held?.plain}, not "ab"`);
    gate.check(a.text === "ab", `unmoved: the log renders ${a.text}, not "ab"`);
  }

  /** {@link Shown}: an unmoved record and a fold, both on the snapshot a fold's stamp committed. */
  async stamped(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    await a.send([a.whole("ab")]);
    await gate.idle();
    await a.catchUp();
    const b = new Author(gate, a.id, undefined);
    await b.catchUp();
    const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
    await b.send([b.whole("xab")]);
    await a.send([a.whole("abc")]);
    await gate.idle();
    const named = { table: "notes", rowId: a.id, field: "plain", ref: a.ref };
    const kept: unknown = await gate.hosted.mutation(slow, {
      ...named,
      spins: 0,
      limit: 1,
      keep: true,
    });
    let answer: Answered | undefined;
    const overlapped = await this.#overlapped(async () => {
      const fold = gate.hosted.mutation(slow, { ...named, spins: SPINS }, { skipQueue: true });
      await new Promise((resolve) => setTimeout(resolve, BEGUN_MS));
      [answer] = await a.send([a.whole("ab", a.run)]);
      await fold;
      await gate.hosted.mutation(release, { job: kept, ...named });
      await gate.hosted.mutation(release, { job, ...named });
    });
    gate.check(overlapped > 0, "stamped: the push committed outside the fold's transaction");
    await a.catchUp();
    const held = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    gate.check(answer?.outcome === "merge", `stamped: the record answered ${answer?.outcome}`);
    gate.check(held?.plain === "xab", `stamped: the row holds ${held?.plain}, not "xab"`);
    gate.check(a.text === "xab", `stamped: the log renders ${a.text}, not "xab"`);
  }

  /** {@link Tail}: Heads reading their writer's rows a quiet fold passed, beside another's row. */
  async keyed(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    await a.send([a.whole("a", a.run)]);
    await gate.idle();
    await a.catchUp();
    await a.send([a.whole("ab", a.run), a.whole("abc", a.run)]);
    await gate.idle();
    await a.catchUp();
    const b = new Author(gate, a.id, undefined);
    await b.catchUp();
    const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
    await b.send([b.whole("abcZ", a.run)]);
    const head = a.record(
      "notes:setRun",
      () => ({ id: a.id, plain: "abcX", run: a.run }),
      (frontier, counter, clock) =>
        a.fold.write(frontier, [a.writer, counter], [a.writer, clock], "abcY"),
      "abcY",
    );
    const typed = (text: string) =>
      a.edits([{ path: [], change: { kind: "insert", rank: 0, text } }], a.run);
    const answers = await a.send([head, typed("Q"), typed("R")]);
    await gate.hosted.mutation(release, {
      job,
      table: "notes",
      rowId: a.id,
      field: "plain",
      ref: a.ref,
    });
    await gate.idle();
    const held = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    const fresh = new Author(gate, a.id, undefined);
    await fresh.catchUp();
    const outcomes = answers.map(({ outcome }) => outcome).join(", ");
    print(`  ${outcomes}; the row holds ${held?.plain}, the log renders ${fresh.text}`);
    gate.check(outcomes === "head, head, head", `keyed: the records answered ${outcomes}`);
    gate.check(held?.plain === "RQabcYZ", `keyed: the row holds ${held?.plain}, not "RQabcYZ"`);
    gate.check(
      fresh.text === held?.plain,
      `keyed: the log renders ${fresh.text}, the row ${held?.plain}`,
    );
  }

  /** {@link Tail}: the documents and queries a Head and a rendering record read past a quiet fold. */
  async counted(): Promise<void> {
    const { gate } = this;
    for (const outcome of ["head", "merge"] as const) {
      const a = await gate.note();
      await a.send([a.whole("a", a.run)]);
      await gate.idle();
      await a.catchUp();
      await a.send([a.whole("ab", a.run), a.whole("abc", a.run)]);
      await gate.idle();
      await a.catchUp();
      const record =
        outcome === "merge"
          ? a.whole("abcd", a.run)
          : a.record(
              "notes:setRun",
              () => ({ id: a.id, plain: "abcX", run: a.run }),
              (frontier, counter, clock) =>
                a.fold.write(frontier, [a.writer, counter], [a.writer, clock], "abcY"),
              "abcY",
            );
      let answer: Answered | undefined;
      const spent = await gate.spent(async () => {
        [answer] = await a.send([record]);
      });
      const pushed = spent.get("embedded:push");
      print(
        `  ${outcome}: answered ${answer?.outcome}, the push read ${pushed?.documents} documents in ${pushed?.queries} queries`,
      );
      gate.check(answer?.outcome === outcome, `counted: the record answered ${answer?.outcome}`);
    }
  }

  /** {@link Tail}: a Head re-reading its push's deferred row, then a joined run handed the tail. */
  async handed(): Promise<void> {
    const { gate } = this;
    const { id, make } = await this.#kinds("handed", "text");
    const a = await make();
    await a.send([a.put("hello")]);
    await gate.idle();
    await a.catchUp();
    const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
    const deferred = a.put("hello there");
    const head = FieldHeads.#differing(a, "hello where");
    const nested = a.record(
      "kinds:nestedAppend",
      () => ({ id, suffix: "!" }),
      (frontier, counter, clock) =>
        a.fold.write(frontier, [a.writer, counter], [a.writer, clock], "hello where!"),
      "a run the replay does not repeat",
    );
    let answers: Answered[];
    try {
      answers = await a.send([deferred, head, nested]);
    } catch (error) {
      return gate.fail(`handed: ${String(error).slice(0, 300)}`);
    }
    await gate.hosted.mutation(release, {
      job,
      table: "kinds",
      rowId: id,
      field: "text",
      ref: a.ref,
    });
    await gate.idle();
    await a.catchUp();
    const fresh = await make();
    const held = (await gate.hosted.query(kindRow, { id })) as Record<string, Value> | null;
    const outcomes = answers.map(({ outcome }) => outcome).join(", ");
    print(
      `  ${outcomes}: the row ${canonicalJson(held?.text ?? null)}, a fresh feed ${canonicalJson(fresh.fold.value(undefined) ?? null)}, a ${canonicalJson(a.fold.value(undefined) ?? null)}`,
    );
    gate.check(
      typeof held?.text === "string" && held.text.endsWith("!"),
      `handed: the row holds ${canonicalJson(held?.text ?? null)}`,
    );
    gate.check(
      fresh.fold.value(undefined) === held?.text,
      "handed: the row and a fresh feed differ",
    );
    gate.check(a.fold.value(undefined) === held?.text, "handed: the row and a differ");
    const dots = fresh.dots.filter((dot, at) => fresh.dots.indexOf(dot) !== at);
    gate.check(dots.length === 0, `handed: two rows under one dot: ${dots.join(", ")}`);
  }

  /** {@link Unplaced}, {@link Dead} */
  async behind(): Promise<void> {
    for (const passed of [5, 50]) await this.#behind(passed);
  }

  async #behind(passed: number): Promise<void> {
    const { gate } = this;
    const { id, make } = await this.#kinds(`behind ${passed}`, "nested");
    const a = await make();
    await a.send([a.put(FieldHeads.#grown(a, 0))]);
    await gate.idle();
    await a.catchUp();
    const d = await make();
    for (let n = 1; n <= passed; n += 1) {
      await a.send([a.put(FieldHeads.#grown(a, n))]);
      await gate.idle();
      await a.catchUp();
    }
    const written = await gate.spent(async () => {
      await a.send([a.put(FieldHeads.#grown(a, passed + 1))]);
    });
    await gate.idle();
    await a.catchUp();
    let answer: Answered | undefined;
    const spent = await gate.spent(async () => {
      [answer] = await d.send([FieldHeads.#differing(d, FieldHeads.#grown(d, 1000))]);
    });
    const [pushed, plain] = [spent.get("embedded:push"), written.get("embedded:push")];
    print(
      `  past ${passed} items: the Head's push read ${pushed?.documents} documents, ${pushed?.bytes} bytes; a's own write ${plain?.documents}, ${plain?.bytes}`,
    );
    const [next] = await d.send([FieldHeads.#differing(d, FieldHeads.#grown(d, 1001))]);
    await gate.idle();
    const held = (await gate.hosted.query(kindRow, { id })) as Record<string, Value> | null;
    const shown = items(held?.nested);
    print(
      `  ${answer?.outcome}: a's items, d read [0] and wrote 1000 then 1001; the row holds ${canonicalJson(shown)}`,
    );
    gate.check(answer?.outcome === "head", `behind: the record answered ${answer?.outcome}`);
    gate.check(next?.outcome === "head", `behind: the next record answered ${next?.outcome}`);
    for (const n of [...Array(passed + 2).keys(), 1000, 1001])
      gate.check(shown.includes(n), `behind: item ${n} is gone from ${canonicalJson(shown)}`);
    await a.catchUp();
    await d.catchUp();
    gate.check(
      canonicalJson(a.fold.value(undefined)) === canonicalJson(held?.nested),
      `behind: the row and a differ: ${canonicalJson(a.fold.value(undefined))}`,
    );
  }

  /** {@link Listed} */
  async beside(): Promise<void> {
    const { gate } = this;
    const { id, make } = await this.#kinds("beside", "page");
    const a = await make();
    const text = (body: string): Value => ({ text: body, marks: [] });
    const block = (body: string): Value => ({ type: "p", content: text(body), children: [] });
    const page = (held: Author, title: string, first: string, added: readonly string[]): Value => {
      const { blocks = [] } = held.fold.value(undefined) as { blocks?: Record<string, Value>[] };
      const [head, ...rest] = blocks;
      return {
        title: text(title),
        blocks: [
          ...(head === undefined ? [block(first)] : [{ ...head, content: text(first) }]),
          ...rest,
          ...added.map(block),
        ],
      };
    };
    await a.send([a.put(page(a, "hello", "abcdef", []))]);
    await gate.idle();
    await a.catchUp();
    const d = await make();
    for (const [title, first, added] of [
      ["hello w", "abcdef", "1"],
      ["hello wo", "abXcdef", "2"],
      ["hello wor", "abXcdef", "3"],
      ["hello worl", "abXcdef", "4"],
    ] as const) {
      await a.send([a.put(page(a, title, first, [added]))]);
      await gate.idle();
      await a.catchUp();
    }
    const replayed = page(d, "hello!", "af", []);
    const authored = page(d, "hello!", "abcde", []);
    const record = d.record(
      "kinds:put",
      () => ({ id, field: "page", value: replayed }),
      (frontier, counter, clock) =>
        d.fold.write(frontier, [d.writer, counter], [d.writer, clock], authored),
      "a run the replay does not repeat",
    );
    const [answer] = await d.send([record]);
    await gate.idle();
    await a.catchUp();
    await d.catchUp();
    const held = (await gate.hosted.query(kindRow, { id })) as Record<string, Value> | null;
    const rendered = canonicalJson(held?.page);
    print(`  ${answer?.outcome}: the row holds ${rendered}`);
    const { title, blocks } = (held?.page ?? {}) as {
      title?: { text: string };
      blocks?: { content: { text: string } }[];
    };
    gate.check(answer?.outcome === "head", `beside: the record answered ${answer?.outcome}`);
    gate.check(
      blocks?.[0]?.content.text === "aXf",
      `beside: a's insert inside d's range: ${blocks?.[0]?.content.text}`,
    );
    gate.check(title?.text.includes("worl") === true, `beside: a's title is gone: ${title?.text}`);
    gate.check(
      title?.text.includes("!") === true,
      `beside: d's title edit is gone: ${title?.text}`,
    );
    gate.check(blocks?.length === 5, `beside: the row holds ${blocks?.length} blocks, not 5`);
    for (const [who, author] of [
      ["a", a],
      ["d", d],
    ] as const)
      gate.check(
        rendered === canonicalJson(author.fold.value(undefined)),
        `beside: the row and ${who} differ: ${canonicalJson(author.fold.value(undefined))}`,
      );
  }

  /** {@link Tail} */
  async adopted(): Promise<void> {
    const { gate } = this;
    for (const [label, written, expected] of [
      ["a delete past the fragment", "hello!", "hello!"],
      ["an append", "big hello! there", "big hello! there"],
    ] as const) {
      const a = await gate.note();
      await a.send([a.whole("hello", a.run)]);
      await gate.idle();
      await a.catchUp();
      await gate.hosted.mutation(outside, { id: a.id, plain: "big hello" });
      const first = a.whole("hello!", a.run);
      const side = {
        ...a.record(
          "notes:setRun",
          () => ({ id: a.id, plain: written, run: a.run }),
          () => [],
        ),
        fields: [],
      };
      const answers = await a.send([first, side]);
      await gate.idle();
      const held = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
      print(
        `  ${label}: ${answers.map(({ outcome }) => outcome).join(", ")}; r2 wrote ${JSON.stringify(written)}, the row holds ${JSON.stringify(held?.plain)}`,
      );
      gate.check(
        held?.plain === expected,
        `adopted: ${label}: the row holds ${JSON.stringify(held?.plain)}, r2 wrote ${JSON.stringify(expected)}`,
      );
    }
  }

  /** {@link Tail} */
  async doubled(): Promise<void> {
    const { gate } = this;
    const { id, make } = await this.#kinds("doubled", "nested");
    const a = await make();
    await a.send([a.put(FieldHeads.#grown(a, 0))]);
    await gate.idle();
    await a.catchUp();
    const value = (at: readonly number[]): Value => ({ list: at.map((n) => ({ n, v: n })) });
    await gate.hosted.mutation(outsideKind, { id, fields: { nested: value([0, 1]) } });
    const first = a.put(value([0, 2]));
    const side = {
      ...a.record(
        "kinds:put",
        () => ({ id, field: "nested", value: value([0, 1, 2, 3]) }),
        () => [],
      ),
      fields: [],
    };
    const answers = await a.send([first, side]);
    await gate.idle();
    const held = (await gate.hosted.query(kindRow, { id })) as Record<string, Value> | null;
    const shown = items(held?.nested);
    print(
      `  ${answers.map(({ outcome }) => outcome).join(", ")}; r2 wrote [0,1,2,3], the row holds ${canonicalJson(shown)}`,
    );
    gate.check(
      canonicalJson(shown) === "[0,1,2,3]",
      `doubled: the row holds ${canonicalJson(shown)}`,
    );
  }

  /** {@link Settled} */
  async timed(): Promise<void> {
    const { gate } = this;
    const text = String(
      await gate.hosted.mutation(probe, { how: "time", run: `timed-${Date.now()}` }),
    );
    const owner = { table: "notes", rowId: "row", name: "plain" };
    const metrics = Object.fromEntries(
      Limit.METRICS.map((metric) => [metric, { used: 0, remaining: Limit.OF[metric] }]),
    );
    const limits: (number | undefined)[] = [];
    let wedged = 0;
    let flips = 0;
    const ctx = {
      meta: { getTransactionMetrics: () => Promise.resolve(metrics) },
      scheduler: {
        runAfter: (_delay: number, _reference: unknown, args: { limit?: number }) => {
          limits.push(args.limit);
          return Promise.resolve("job");
        },
      },
      runQuery: (reference: unknown) =>
        Promise.resolve(
          reference === "control" ? { owner, term: 0 } : { live: false, term: 0, owner },
        ),
      runMutation: (reference: unknown) => {
        if (reference === "wedge") wedged += 1;
        else if (reference === "flip") flips += 1;
        else if (reference !== "hand") throw new Error(text);
        return Promise.resolve(false);
      },
    };
    const settle: unknown = Reflect.construct(Settle, [
      {
        component: { fields: { control: "control", hand: "hand", flip: "flip", wedge: "wedge" } },
        schema,
      },
    ]);
    const run: unknown = Reflect.get(Object(Reflect.get(Object(settle), "run")), "_handler");
    if (typeof run !== "function") throw new Error("no handler");
    let limit: number | undefined;
    for (let attempt = 0; attempt < 13; attempt += 1) {
      const at = limits.length;
      await Reflect.apply(run, undefined, [
        ctx,
        { ref: "ref", term: 0, ...(limit === undefined ? {} : { limit }) },
      ]);
      limit = limits[at];
      if (limit === undefined) break;
    }
    print(
      `  ${JSON.stringify(text)}: narrowed ${canonicalJson(limits)}, ${flips} flip, ${wedged} wedge`,
    );
    gate.check(
      canonicalJson(limits) === "[1024,512,256,128,64,32,16,8,4,2,1,0]",
      `timed: a timed-out fold handed successors ${canonicalJson(limits)}`,
    );
    gate.check(flips === 1, `timed: ${flips} flips at the one row`);
  }

  /** {@link Shown} */
  async first(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
    await a.send([a.whole("first", a.run)]);
    const named: unknown = await gate.hosted.query(digest, { field: a.ref });
    await gate.hosted.mutation(release, {
      job,
      table: a.table,
      rowId: a.id,
      field: a.field,
      ref: a.ref,
    });
    await gate.idle();
    print(
      `  the digest a settle reads names the row: ${named === hashValue(Domain.PLAIN, "first")}`,
    );
    gate.check(
      named === hashValue(Domain.PLAIN, "first"),
      "first: the digest reads the compile-less adopt's, past the row its push flagged",
    );
  }

  /** {@link Seeded} */
  async spelled(): Promise<void> {
    const { gate } = this;
    const { id, make } = await this.#kinds("spelled", "nested");
    const a = await make();
    const lineage = Minted.text("notes", Uint8Array.of(...randomBytes(8), 0, 0, 0, 0, 0, 0, 0, 1));
    const insert = {
      ...a.record(
        "notes:create",
        () => ({}),
        () => [],
      ),
      fields: [],
      inserts: [{ ordinal: 0, table: "notes", localId: lineage }],
    };
    const { answers } = (await gate.hosted.mutation(push, a.batch([insert]))) as {
      answers: { outcome: string; effects?: { inserts: { id: string }[] } }[];
    };
    const hostedId = answers[0]?.effects?.inserts[0]?.id;
    print(`  the insert answered ${answers[0]?.outcome}: minted ${lineage}, hosted ${hostedId}`);
    if (hostedId === undefined) return gate.fail("spelled: the insert named no row");
    const ref = Lineage.ref("kinds", id, "nested");
    const { cap, upTo } = (await gate.hosted.mutation(grant, { field: ref })) as {
      cap: string;
      upTo: bigint;
    };
    await gate.hosted.mutation(outsideKind, { id, fields: { nested: { ids: [hostedId] } } });
    const opened = async (ids: readonly string[]): Promise<{ upTo: bigint }[]> => {
      const answer = (await gate.hosted.mutation(push, {
        request: {
          kind: "open",
          runtime: RUNTIME,
          epoch: gate.epoch,
          fields: [
            {
              table: "kinds",
              rowId: id,
              field: "nested",
              digest: hashValue(Domain.PLAIN, { ids: [...ids] }),
              cap,
              upTo,
            },
          ],
        },
      })) as { fields: { upTo: bigint }[] };
      return answer.fields;
    };
    const seeded = await opened([hostedId]);
    print(`  the hosted spelling starts the field: ${seeded.length} answers`);
    gate.check(seeded.length === 1, "spelled: the hosted spelling proved nothing");
    const bound = await opened([lineage]);
    print(`  the lineage spelling, bound ${bound[0]?.upTo} past ${upTo}`);
    gate.check(
      bound[0] !== undefined && bound[0].upTo > upTo,
      "spelled: the lineage spelling missed the seed's bound",
    );
  }

  /** {@link Wedged} */
  async waiting(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
    await a.send([a.whole("shown", a.run)]);
    await a.send([a.whole("shown, then deferred")]);
    const reader = new Author(gate, a.id, undefined, a.table, a.field, a.kind);
    await reader.catchUp();
    const held = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    print(`  held: the row ${JSON.stringify(held?.plain)}, a feed ${JSON.stringify(reader.text)}`);
    gate.check(held?.plain === "shown", `waiting: the row holds ${JSON.stringify(held?.plain)}`);
    gate.check(reader.text === "shown", `waiting: a feed folds ${JSON.stringify(reader.text)}`);
    await gate.hosted.mutation(release, {
      job,
      table: a.table,
      rowId: a.id,
      field: a.field,
      ref: a.ref,
    });
    await gate.idle();
    await reader.catchUp();
    const after = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    print(
      `  woken: the row ${JSON.stringify(after?.plain)}, a feed ${JSON.stringify(reader.text)}`,
    );
    gate.check(after?.plain === "shown, then deferred", `waiting: woken, ${after?.plain}`);
    gate.check(reader.text === after?.plain, `waiting: woken, a feed ${reader.text}`);
  }

  /** {@link Adopted}, {@link Hosted} */
  async adopting(): Promise<void> {
    const list = (...at: number[]): Value => ({ list: at.map((n) => ({ n, v: n })) });
    const cases: readonly (readonly [string, string, Value, Value, Value])[] = [
      ["text", "text", "hello", "goodbye", "goodbye!"],
      ["text", "text", "hello", "goodbye", "goodnight"],
      ["text", "text", "hello world", "hello there", "hello"],
      ["text", "text", "hello", "goodbye", "goodbye"],
      ["count", "count", 5, 10, 11],
      ["count", "count", 5, 10, 10],
      ["list", "nested", list(0, 1), list(0, 2), list(0, 2, 3)],
      ["list", "nested", list(0, 1), list(0, 2), list(0, 2)],
      ["doc", "map", { a: 1, b: 2 }, { a: 3, b: 2 }, { a: 3, b: 4 }],
      ["doc", "map", { a: 1, b: 2 }, { a: 3, b: 2 }, { a: 3, b: 2 }],
    ];
    for (const [label, field, logged, plain, hosted] of cases)
      await this.#adopting(label, field, logged, plain, hosted);
  }

  /** {@link Keyed}, {@link Stamped}, {@link Adopted} */
  async tied(): Promise<void> {
    const tree =
      (v: number) =>
      (held: Value | undefined): Value => {
        const [node] = Values.items(Values.get(held, "tree"));
        return { tree: [{ ...Values.object(node), v }] };
      };
    const cases: readonly (readonly [
      string,
      string,
      Value,
      (held: Value | undefined) => Value,
      (held: Value | undefined) => Value,
    ])[] = [
      ["doc key", "map", { a: 1, b: 2 }, () => ({ a: 2, b: 2 }), () => ({ a: 3, b: 2 })],
      ["cell", "nested", { cell: "logged" }, () => ({ cell: "plain" }), () => ({ cell: "record" })],
      ["tree node key", "nested", { tree: [{ v: 1, children: [] }] }, tree(2), tree(3)],
    ];
    for (const adoptedFirst of [false, true])
      for (const [label, field, logged, plain, written] of cases)
        await this.#tied(label, field, logged, plain, written, adoptedFirst);
  }

  async #tied(
    label: string,
    field: string,
    logged: Value,
    plain: (held: Value | undefined) => Value,
    written: (held: Value | undefined) => Value,
    adoptedFirst: boolean,
  ): Promise<void> {
    const { gate } = this;
    const { id, make } = await this.#kinds(`tied-${label}`, field);
    const a = await make();
    await a.send([a.put(logged)]);
    await gate.idle();
    await a.catchUp();
    const base = a.fold.value(undefined);
    const outside = plain(base);
    await gate.hosted.mutation(outsideKind, { id, fields: { [field]: outside } });
    if (adoptedFirst) await gate.hosted.mutation(putKind, { id, field, value: outside });
    const wrote = written(base);
    const answers = await a.send([a.put(wrote)]);
    await gate.idle();
    const want = unminted(wrote);
    const held = unminted(Values.get(await gate.hosted.query(kindRow, { id }), field));
    await a.catchUp();
    const d = await make();
    const name = `tied ${label}, the plain write adopted ${adoptedFirst ? "before the push" : "by the push"}`;
    print(
      `  ${name}: ${answers.map(({ outcome }) => outcome).join(", ")}; the record wrote ${want} over ${unminted(outside)}, the row holds ${held}, a ${unminted(a.fold.value(undefined))}, d ${unminted(d.fold.value(undefined))}`,
    );
    gate.check(held === want, `${name}: the row holds ${held}`);
    for (const [who, author] of new Map([
      ["a", a],
      ["d", d],
    ]))
      gate.check(
        unminted(author.fold.value(undefined)) === want,
        `${name}: ${who} holds ${unminted(author.fold.value(undefined))}`,
      );
  }

  async #adopting(
    label: string,
    field: string,
    logged: Value,
    plain: Value,
    hosted: Value,
  ): Promise<void> {
    const { gate } = this;
    const { id, make } = await this.#kinds(`adopting-${label}`, field);
    const a = await make();
    await a.send([a.put(logged)]);
    await gate.idle();
    await a.catchUp();
    const d = await make();
    await gate.hosted.mutation(outsideKind, { id, fields: { [field]: plain } });
    try {
      await gate.hosted.mutation(putKind, { id, field, value: hosted });
    } catch (error) {
      return gate.fail(
        `adopting ${label} ${canonicalJson(hosted)}: ${error instanceof Error ? error.message.slice(0, 200) : String(error)}`,
      );
    }
    await gate.idle();
    const read = async (): Promise<string> =>
      unminted(((await gate.hosted.query(kindRow, { id })) as Record<string, Value>)[field]);
    const name = `adopting ${label} ${canonicalJson(logged)} -> ${canonicalJson(plain)} -> ${canonicalJson(hosted)}`;
    const want = unminted(hosted);
    const held = await read();
    await a.catchUp();
    await d.catchUp();
    print(`  ${name}: the row holds ${held}; a ${unminted(a.fold.value(undefined))}`);
    gate.check(held === want, `${name}: the row holds ${held}`);
    for (const [who, author] of [
      ["a", a],
      ["d", d],
    ] as const)
      gate.check(
        unminted(author.fold.value(undefined)) === want,
        `${name}: ${who} holds ${unminted(author.fold.value(undefined))}`,
      );
    await a.send([a.put(logged)]);
    await gate.idle();
    await a.catchUp();
    await d.catchUp();
    const after = await read();
    gate.check(after === unminted(logged), `${name}: after a push the row holds ${after}`);
    gate.check(
      unminted(d.fold.value(undefined)) === after,
      `${name}: after a push d holds ${unminted(d.fold.value(undefined))}`,
    );
  }

  /** {@link Unplaced}, {@link Shown} */
  async deferred(): Promise<void> {
    const cases: readonly (readonly [string, string, string, string | undefined, string])[] = [
      ["an insert", "ab", "abX", "abXY", "abXZ"],
      ["a delete", "abc", "aXbc", "aXbcY", "aXc"],
      ["an insert, no row", "ab", "abX", undefined, "abZ"],
      ["a delete, no row", "abc", "abcX", undefined, "ac"],
    ];
    for (const [label, shown, deferred, authored, written] of cases)
      await this.#deferred(label, shown, deferred, authored, written);
  }

  async #deferred(
    label: string,
    shown: string,
    deferred: string,
    authored: string | undefined,
    written: string,
  ): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    await a.send([a.whole(shown, a.run)]);
    await gate.idle();
    await a.catchUp();
    const args = () => ({ id: a.id, plain: written, run: a.run });
    const first = a.whole(deferred);
    const head =
      authored === undefined
        ? { ...a.record("notes:setRun", args, () => []), fields: [] }
        : a.record(
            "notes:setRun",
            args,
            (frontier, counter, clock) =>
              a.fold.write(frontier, [a.writer, counter], [a.writer, clock], authored),
            "a run the replay does not repeat",
          );
    let answers: Answered[];
    try {
      answers = await a.send([first, head]);
    } catch (error) {
      return gate.fail(`deferred ${label}: ${String(error).slice(0, 300)}`);
    }
    await gate.idle();
    await a.catchUp();
    const fresh = new Author(gate, a.id, undefined, a.table, a.field, a.kind);
    await fresh.catchUp();
    const held = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    print(
      `  ${label}: ${answers.map(({ outcome }) => outcome).join(", ")}; ${shown}, deferred ${deferred}, the Head wrote ${written}: the row ${held?.plain}, a fresh feed ${fresh.text}, a ${a.text}`,
    );
    gate.check(held?.plain === fresh.text, `deferred ${label}: the row and a fresh feed differ`);
    gate.check(held?.plain === a.text, `deferred ${label}: the row and its writer differ`);
    gate.check(held?.plain === written, `deferred ${label}: the row holds ${held?.plain}`);
  }

  /** {@link Omitted} */
  async emptied(): Promise<void> {
    const { gate } = this;
    for (const by of ["pushed", "hosted"] as const) {
      const { id, make } = await this.#kinds(`emptied ${by}`, "nested");
      const a = await make();
      await a.send([a.put({ list: [{ n: 0, v: 0 }] })]);
      await gate.idle();
      await a.catchUp();
      if (by === "pushed") await a.send([a.put({})]);
      else await gate.hosted.mutation(putKind, { id, field: "nested", value: {} });
      await gate.idle();
      await a.catchUp();
      const fresh = await make();
      const held = (await gate.hosted.query(kindRow, { id })) as Record<string, Value> | null;
      const [row, folded, own] = [
        held?.nested,
        fresh.fold.value(undefined),
        a.fold.value(undefined),
      ];
      print(
        `  ${by}: {list:[x]} written {}: the row ${unminted(row)}, a fresh feed ${unminted(folded)}, a ${unminted(own)}`,
      );
      gate.check(unminted(row) === "{}", `emptied ${by}: the row holds ${unminted(row)}`);
      gate.check(unminted(folded) === "{}", `emptied ${by}: a fresh feed ${unminted(folded)}`);
      gate.check(unminted(own) === "{}", `emptied ${by}: a holds ${unminted(own)}`);
    }
  }

  /** {@link Omitted} */
  async omitted(): Promise<void> {
    const { gate } = this;
    const routes: readonly (readonly [string, Value, Value, Value])[] = [
      [
        "list",
        [{ n: 0, v: 0 }],
        [
          { n: 0, v: 0 },
          { n: 1, v: 1 },
        ],
        [],
      ],
      ["title", "hi", "hiya", ""],
      ["tally", 3, 5, 3],
    ];
    for (const [key, seed, grown, emptied] of routes)
      for (const first of ["omitted", "emptied"] as const) {
        const { id, make } = await this.#kinds(`omitted ${key} ${first}`, "nested");
        const a = await make();
        await a.send([a.put({ [key]: seed })]);
        await gate.idle();
        await a.catchUp();
        const b = await make();
        const omit = async (): Promise<void> => {
          await b.send([b.put({})]);
          await gate.idle();
        };
        const empty = async (): Promise<void> => {
          await a.send([a.put({ [key]: grown })]);
          await gate.idle();
          await a.send([a.put({ [key]: emptied })]);
          await gate.idle();
        };
        if (first === "omitted") await omit().then(empty);
        else await empty().then(omit);
        await a.catchUp();
        await b.catchUp();
        const fresh = await make();
        const held = (await gate.hosted.query(kindRow, { id })) as Record<string, Value> | null;
        const [row, folded, own, other] = [
          unminted(held?.nested),
          unminted(fresh.fold.value(undefined)),
          unminted(a.fold.value(undefined)),
          unminted(b.fold.value(undefined)),
        ];
        print(
          `  ${key}, ${first} first: the row ${row}, a fresh feed ${folded}, a ${own}, b ${other}`,
        );
        for (const [named, value] of [
          ["the row", row],
          ["a fresh feed", folded],
          ["a", own],
          ["b", other],
        ])
          gate.check(value === "{}", `omitted ${key}, ${first} first: ${named} holds ${value}`);
      }
  }

  /** {@link Snapshot} */
  async nested(): Promise<void> {
    const { gate } = this;
    const { id, make } = await this.#kinds("nested adopt", "text");
    const a = await make();
    await a.send([a.put("hello")]);
    await gate.idle();
    await a.catchUp();
    await gate.hosted.mutation(outsideKind, { id, fields: { text: "hello world" } });
    const record = a.record(
      "kinds:nestedAppend",
      () => ({ id, suffix: "!" }),
      (frontier, counter, clock) =>
        a.fold.write(frontier, [a.writer, counter], [a.writer, clock], "hello!"),
      "hello world!",
    );
    let answers: Answered[];
    try {
      answers = await a.send([record]);
    } catch (error) {
      return gate.fail(`nested: ${String(error).slice(0, 300)}`);
    }
    await gate.idle();
    await a.catchUp();
    const fresh = await make();
    const held = (await gate.hosted.query(kindRow, { id })) as Record<string, Value> | null;
    print(
      `  ${answers.map(({ outcome }) => outcome).join(", ")}: the row ${canonicalJson(held?.text ?? null)}, a fresh feed ${canonicalJson(fresh.fold.value(undefined) ?? null)}, a ${canonicalJson(a.fold.value(undefined) ?? null)}`,
    );
    gate.check(
      typeof held?.text === "string" && held.text.includes("world") && held.text.includes("!"),
      `nested: the row holds ${canonicalJson(held?.text ?? null)}`,
    );
    gate.check(
      fresh.fold.value(undefined) === held?.text,
      "nested: the row and a fresh feed differ",
    );
    gate.check(a.fold.value(undefined) === held?.text, "nested: the row and a differ");
    const dots = fresh.dots.filter((dot, at) => fresh.dots.indexOf(dot) !== at);
    print(`  a fresh feed read ${fresh.dots.length} rows, ${dots.length} under a dot already read`);
    gate.check(dots.length === 0, `nested: two rows under one dot: ${dots.join(", ")}`);
  }
}
