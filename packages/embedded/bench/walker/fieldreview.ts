import type { Value } from "convex/values";
import { BaseConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { canonicalJson } from "../../src/lib/hash";
import { Fragment } from "../../src/component/sequenced/fragment";
import { Lineage } from "../../src/component/sequenced/lineage";
import { Kinds } from "../../src/server/kinds";
import type { Edit } from "../../src/sequence/op";
import { Fold } from "../../src/sequence/fold/field";
import type { Kind } from "../../src/sequence/schema";
import schema from "../linear/convex/schema";
import { Caller, inserted } from "./fieldauth";
import { Author, FieldLog } from "./fieldlog";
import type { Unwritten } from "../../../../docs/spec/fields/kinds.yaml";
import type { Carried } from "../../../../docs/spec/fields/merge.yaml";
import type {
  Exit,
  Feed,
  Moved,
  Filed,
  Settled,
  Split,
  Unplaced,
} from "../../../../docs/spec/fields/log.yaml";

const push = makeFunctionReference<"mutation">("embedded:push");
const pull = makeFunctionReference<"query">("embedded:pull");
const create = makeFunctionReference<"mutation">("guarded:create");
const give = makeFunctionReference<"mutation">("guarded:give");
const row = makeFunctionReference<"query">("fieldlog:row");
const kindRow = makeFunctionReference<"query">("fieldlog:kind");
const control = makeFunctionReference<"query">("fieldlog:control");
const hold = makeFunctionReference<"mutation">("fieldlog:hold");
const release = makeFunctionReference<"mutation">("fieldlog:release");
const late = makeFunctionReference<"mutation">("fieldlog:late");
const remove = makeFunctionReference<"mutation">("notes:remove");
const outside = makeFunctionReference<"mutation">("fieldlog:outside");
const seedKinds = makeFunctionReference<"mutation">("kinds:seed");
const collected = makeFunctionReference<"query">("fieldlog:collected");
const kept = makeFunctionReference<"query">("sequencer:kept");
const TABLE = "notes";
const FIELD = "plain";

const lines = (event: Record<string, unknown>): string[][] =>
  (Array.isArray(event.logLines) ? event.logLines : []).map((line: unknown) => {
    const messages: unknown =
      typeof line === "object" && line !== null ? Reflect.get(line, "messages") : undefined;
    return Array.isArray(messages)
      ? messages.map((part) => String(part).replace(/^'|'$/g, ""))
      : [];
  });

interface Folds {
  readonly queries: number;
  readonly documents: number;
  readonly folds: number;
}

/** The most queries and documents one `fields/fold` call of `events` spent, and how many ran. */
const folded = (events: readonly Record<string, unknown>[]): Folds => {
  const out = { queries: 0, documents: 0, folds: 0 };
  for (const event of events) {
    let [queries, documents] = [0, 0];
    for (const messages of lines(event)) {
      const at = messages.findIndex((part) => /^embedded-bench-(call|run)$/.test(part));
      if (at < 0) continue;
      const [spent, read] = [Number(messages[at + 7]) || 0, Number(messages[at + 8]) || 0];
      if (messages[at + 2]?.endsWith("fields/fold") === true) {
        out.folds += 1;
        out.queries = Math.max(out.queries, spent - queries);
        out.documents = Math.max(out.documents, read - documents);
      }
      [queries, documents] = [spent, read];
    }
  }
  return out;
};

interface Tabled {
  readonly page: Record<string, unknown>[];
  readonly isDone: boolean;
  readonly continueCursor: string;
}

interface Admin {
  setAdminAuth(token: string): void;
  subscribe(name: string, args: Record<string, unknown>, options: { componentPath: string }): void;
  localQueryResultByToken(token: string): Tabled | undefined;
}

const table = async (name: string): Promise<Record<string, unknown>[]> => {
  const url = process.env.CONVEX_SELF_HOSTED_URL ?? "";
  const key = process.env.CONVEX_SELF_HOSTED_ADMIN_KEY ?? "";
  const rows: Record<string, unknown>[] = [];
  let cursor: string | null = null;
  for (let done = false; !done;) {
    const arrived = Promise.withResolvers<Tabled>();
    const base = new BaseConvexClient(
      url,
      (tokens) => {
        for (const token of tokens) {
          try {
            const result = admin.localQueryResultByToken(token);
            if (result !== undefined) arrived.resolve(result);
          } catch (cause) {
            arrived.reject(cause);
          }
        }
      },
      { unsavedChangesWarning: false },
    );
    const admin = base as unknown as Admin;
    admin.setAdminAuth(key);
    admin.subscribe(
      "_system/cli/tableData",
      { table: name, order: "asc", paginationOpts: { cursor, numItems: 10000 } },
      { componentPath: "embedded" },
    );
    const answer = await arrived.promise;
    await base.close();
    rows.push(...answer.page);
    ({ isDone: done, continueCursor: cursor } = answer);
  }
  return rows;
};

interface Keys {
  readonly pages: number;
  readonly rows: number;
  readonly most: number;
  readonly runsThere: number;
  readonly runs: number;
  readonly over: number;
  readonly unplaced: number;
}

const print = (line: string): void => {
  process.stdout.write(`${line}\n`);
};

interface Owned {
  readonly term: number;
  readonly job?: string;
}

interface Note {
  readonly id: string;
  readonly ref: string;
  readonly author: Author;
  readonly grant: { cap: string | undefined; upTo: bigint | undefined };
}

const nested = (): Kind => {
  const field = schema.analysis.storeSchema.tables
    .find(({ name }) => name === "kinds")
    ?.mergeFields?.find(({ field: named }) => named === "nested");
  if (field === undefined) throw new Error("no nested field");
  return Kinds.of(field);
};

export class FieldReview {
  readonly #alice: Caller;
  readonly #bob: Caller;
  #opened = false;

  constructor(private readonly gate: FieldLog) {
    this.#alice = new Caller(gate.url, "alice", gate.epoch);
    this.#bob = new Caller(gate.url, "bob", gate.epoch);
  }

  static sections(gate: FieldLog): readonly (readonly [string, () => Promise<void>])[] {
    const review = new FieldReview(gate);
    return [
      ["review resend: a flipped row's receipt", () => review.resend()],
      ["review silent: a flipped row with no capability", () => review.silent()],
      ["review reached: a declared key at an older frontier", () => review.reached()],
      ["review presence: a run branching on a key's presence", () => review.presence()],
      ["review omission: a key omitted beside another device's item", () => review.omission()],
      ["review lagged: a record behind its own last row", () => review.lagged()],
      ["review stranded: a settle's empty fold beside a push", () => review.stranded()],
      ["review purge: a record past a collected row", () => review.purge()],
      ["review naming: a rendering record naming an unsettled row", () => review.naming()],
      ["review reopen: a removed holder's open", () => review.reopen()],
      ["review oracle: an open with no capability", () => review.oracle()],
      ["review shown: a stale capability's answer", () => review.shown()],
      ["review unrendered: rows at or below the bound", () => review.unrendered()],
      ["review history: a capability reads the log", () => review.history()],
      ["review columns: a read row's plain columns", () => review.columns()],
      ["review answer: a write's answer rows", () => review.answer()],
      ["review cascade: a row built on a row that flips", () => review.cascade()],
      ["review churn: a key rewritten", () => review.churn()],
      ["review dead: keys set and unset", () => review.dead()],
      ["review open: reads per row", () => review.open()],
      ["review backlog: a feed behind an unshown row", () => review.backlog()],
      ["review behind: a push from an old frontier", () => review.behind()],
      ["review writers: a field's writers ever", () => review.writers()],
      ["review lifetime: a text's root over 1,000 writers", () => review.lifetime()],
      ["review tipped: one row's ops tipping 36 full pages", () => review.tipped()],
      ["review rows at a key: fieldIds rows against a page's runs", () => review.keyed()],
    ];
  }

  async #open(): Promise<void> {
    if (this.#opened) return;
    await this.#alice.open();
    await this.#bob.open();
    this.#opened = true;
  }

  #written(author: Author, text: string): Record<string, unknown> {
    return author.record(
      "guarded:set",
      () => ({ id: author.id, plain: text }),
      (frontier, counter, clock) =>
        author.fold.write(frontier, [author.writer, counter], [author.writer, clock], text),
      text,
    );
  }

  async #note(text: string): Promise<Note> {
    await this.#open();
    const id = String(await this.#alice.hosted.mutation(create, {}));
    await this.gate.idle();
    const first = await this.#alice.grant("guarded:read", id);
    const author = this.#alice.author(id, first);
    const [answer] = await author.send([this.#written(author, text)]);
    this.gate.check(answer?.outcome === "merge", `the first write answered ${answer?.outcome}`);
    await this.gate.idle();
    const grant = await this.#alice.grant("guarded:read", id);
    return { id, ref: Lineage.ref(TABLE, id, FIELD), author, grant };
  }

  async #overflow(): Promise<{
    a: Author;
    b: Author;
    fresh: Author;
    records: Map<string, Record<string, unknown>>;
  }> {
    const { gate } = this;
    const a = await gate.note();
    const base = "x".repeat(990_000);
    await a.send([a.whole(base)]);
    await gate.idle();
    await a.catchUp();
    const b = new Author(gate, a.id, a.cap, a.table, a.field);
    await b.catchUp();
    const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
    const fromA = a.whole(`${base}${"a".repeat(40_000)}`);
    const fromB = b.whole(`${"b".repeat(40_000)}${base}`);
    await Promise.all([a.send([fromA]), b.send([fromB])]);
    await gate.hosted.mutation(release, {
      job,
      table: a.table,
      rowId: a.id,
      field: a.field,
      ref: a.ref,
    });
    await gate.idle();
    const fresh = new Author(gate, a.id, a.cap, a.table, a.field);
    await fresh.catchUp();
    return {
      a,
      b,
      fresh,
      records: new Map([
        [`${a.writer.hex}:${Number(fromA.counter) + 1}`, fromA],
        [`${b.writer.hex}:${Number(fromB.counter) + 1}`, fromB],
      ]),
    };
  }

  async resend(): Promise<void> {
    const { gate } = this;
    const { a, b, fresh, records } = await this.#overflow();
    gate.check(fresh.flipped.size === 1, `${fresh.flipped.size} rows flipped`);
    const [dot] = [...fresh.flipped];
    if (dot === undefined) return;
    const record = records.get(dot);
    const writer = dot.startsWith(a.writer.hex) ? a : b;
    if (record === undefined) throw new Error(`no record for ${dot}`);
    const { answers } = (await gate.hosted.mutation(push, writer.batch([record], -1))) as {
      answers: { outcome: string; fields?: { field: string; row?: ArrayBuffer }[] }[];
    };
    const [answer] = answers;
    print(
      `  the flipped row's resend: ${answer?.outcome}, fields ${canonicalJson(answer?.fields?.map(({ field, row: held }) => ({ field, row: held !== undefined })) ?? [])}`,
    );
    gate.check(
      answer?.fields?.some(({ field, row: held }) => field === a.ref && held === undefined) ===
        true,
      "a resend of a flipped row names no refused field: its device is told merge",
    );
  }

  async silent(): Promise<void> {
    const { gate } = this;
    const { a, fresh } = await this.#overflow();
    const stalled = new Author(gate, a.id, undefined, a.table, a.field);
    print(
      `  a writer with no capability has no feed: ${stalled.cap === undefined}; its flip is named only on a resend (${fresh.flipped.size} flipped)`,
    );
  }

  async reached(): Promise<void> {
    const { gate } = this;
    const kind = nested();
    for (const [label, older] of [
      ["an omission beside it", { cell: "y" }],
      ["a written empty", { list: [] }],
    ] as const) {
      const id = String(await gate.hosted.mutation(seedKinds, { run: `reached-${label}` }));
      await gate.idle();
      const a = new Author(gate, id, undefined, "kinds", "nested", kind);
      const b = new Author(gate, id, undefined, "kinds", "nested", kind);
      await a.catchUp();
      await b.catchUp();
      await b.send([b.put({ list: [{ n: 1, v: 1 }] })]);
      await gate.idle();
      const before = await gate.spent(async () => {
        const [answer] = await a.send([a.put(older as Value)]);
        print(`  ${label}, at a frontier before the list: ${answer?.outcome}`);
        gate.check(answer?.outcome === "merge", `${label} answered ${answer?.outcome}`);
      });
      FieldLog.table(before);
      await gate.idle();
      await a.catchUp();
      await b.catchUp();
      const held = (await gate.hosted.query(kindRow, { id })) as Record<string, Value> | null;
      const rendered = canonicalJson(held?.nested);
      print(
        `  the row holds ${rendered}, a ${canonicalJson(a.fold.value(undefined))}, b ${canonicalJson(b.fold.value(undefined))}`,
      );
      gate.check(rendered === canonicalJson(a.fold.value(undefined)), `${label}: row and a differ`);
      gate.check(rendered === canonicalJson(b.fold.value(undefined)), `${label}: row and b differ`);
      gate.check(rendered.includes('"n":1'), `${label}: b's item was lost`);
    }
  }

  /** {@link Unwritten} */
  async presence(): Promise<void> {
    const { gate } = this;
    const kind = nested();
    for (const [label, name, args] of [
      ["spreads the doc back", "kinds:spread", { cell: "absent" }],
      ["branches on the key", "kinds:presence", {}],
    ] as const) {
      const id = String(await gate.hosted.mutation(seedKinds, { run: `presence-${label}` }));
      await gate.idle();
      const a = new Author(gate, id, undefined, "kinds", "nested", kind);
      const b = new Author(gate, id, undefined, "kinds", "nested", kind);
      await a.catchUp();
      await b.catchUp();
      await b.send([b.put({ list: [{ n: 1, v: 1 }] })]);
      await gate.idle();
      const [answer] = await a.send([
        a.record(
          name,
          () => ({ id, ...args }),
          (frontier, counter, clock) =>
            a.fold.write(frontier, [a.writer, counter], [a.writer, clock], { cell: "absent" }),
          { cell: "absent" },
        ),
      ]);
      await gate.idle();
      await a.catchUp();
      await b.catchUp();
      const held = (await gate.hosted.query(kindRow, { id })) as Record<string, Value> | null;
      const rendered = canonicalJson(held?.nested);
      print(
        `  a run that ${label}, its device having seen no list: ${answer?.outcome}, ${rendered}`,
      );
      gate.check(
        answer?.outcome === "merge",
        `the replay read a list its frontier does not know: ${answer?.outcome}`,
      );
      gate.check(rendered.includes('"n":1'), `b's item was lost: ${rendered}`);
      gate.check(rendered === canonicalJson(a.fold.value(undefined)), "the row and a differ");
      gate.check(rendered === canonicalJson(b.fold.value(undefined)), "the row and b differ");
    }
  }

  async omission(): Promise<void> {
    const { gate } = this;
    const kind = nested();
    const id = String(await gate.hosted.mutation(seedKinds, { run: "omission" }));
    await gate.idle();
    const a = new Author(gate, id, undefined, "kinds", "nested", kind);
    const b = new Author(gate, id, undefined, "kinds", "nested", kind);
    await a.catchUp();
    await a.send([a.put({ list: [{ n: 1, v: 1 }] })]);
    await gate.idle();
    await a.catchUp();
    await b.catchUp();
    const list = (b.fold.value(undefined) as { list: Value[] }).list;
    await b.send([b.put({ list: [...list, { n: 2, v: 2 }] })]);
    const [answer] = await a.send([a.put({})]);
    print(`  a's omission of the key its own rows render, b's item beside it: ${answer?.outcome}`);
    await gate.idle();
    await a.catchUp();
    await b.catchUp();
    const held = (await gate.hosted.query(kindRow, { id })) as Record<string, Value> | null;
    const rendered = canonicalJson(held?.nested);
    print(
      `  the row holds ${rendered}, a ${canonicalJson(a.fold.value(undefined))}, b ${canonicalJson(b.fold.value(undefined))}`,
    );
    gate.check(rendered === canonicalJson(a.fold.value(undefined)), "the row and a differ");
    gate.check(rendered === canonicalJson(b.fold.value(undefined)), "the row and b differ");
    if (!rendered.includes('"n":2'))
      print("    remaining: the engine's Diff authors no retraction, so the Head removed b's item");
  }

  async lagged(): Promise<void> {
    const { gate } = this;
    const ROUNDS = 40;
    for (const paced of [true, false]) {
      const author = await gate.note();
      await author.send([author.whole("one")]);
      await gate.idle();
      await author.catchUp();
      let text = author.text;
      const spent = await gate.spent(async () => {
        for (let at = 0; at < ROUNDS; at += 1) {
          text += "t";
          const [answer] = await author.send([author.whole(text)]);
          gate.check(answer?.outcome === "merge", `a push answered ${answer?.outcome}`);
          if (paced) await gate.idle();
        }
      });
      const held = spent.get("embedded:push");
      print(
        `  ${paced ? "each settled first" : "back to back"}: ${ROUNDS} pushes, ${held?.runs} runs, ${(held?.documents ?? 0) / ROUNDS} documents and ${Math.round((held?.bytes ?? 0) / ROUNDS)} bytes a push, ${held?.occ} conflicts on ${[...(held?.conflicted ?? [])].join(",") || "nothing"}`,
      );
      FieldLog.table(spent);
      await gate.idle();
      const value = (await gate.hosted.query(row, { id: author.id })) as { plain?: string } | null;
      gate.check(value?.plain === text, `the row holds ${value?.plain}`);
    }
  }

  async stranded(): Promise<void> {
    const { gate } = this;
    const author = await gate.note();
    await author.send([author.whole("settled")]);
    await gate.idle();
    await author.catchUp();
    const named = { table: author.table, rowId: author.id, field: author.field, ref: author.ref };
    const beside = new ConvexHttpClient(gate.url);
    let stranded = 0;
    let overlapped = 0;
    let retried = 0;
    let timedOut = 0;
    const ROUNDS = 20;
    for (let round = 0; round < ROUNDS; round += 1) {
      const job: unknown = await gate.hosted.mutation(hold, { field: author.ref });
      const text = `written ${round}`;
      let finished = false;
      let stepped = false;
      const spent = await gate.spent(async () => {
        const racing = (
          beside.mutation(late, named) as Promise<{ job: string | null; more: boolean }>
        ).then(
          () => {
            finished = true;
            stepped = true;
          },
          () => {
            finished = true;
            timedOut += 1;
          },
        );
        await new Promise((resolve) => setTimeout(resolve, 40));
        await author.send([author.whole(text)]);
        if (!finished) overlapped += 1;
        await racing;
      });
      retried += spent.get("fieldlog:late")?.occ ?? 0;
      await gate.idle();
      const held = (await gate.hosted.query(row, { id: author.id })) as { plain?: string } | null;
      if (stepped && held?.plain !== text) {
        stranded += 1;
        print(`  round ${round}: the row holds "${held?.plain}", not "${text}"`);
      }
      await gate.hosted.mutation(release, { job, ...named });
      await gate.idle();
      await author.catchUp();
    }
    print(
      `  ${ROUNDS} rounds: the push committed inside the step in ${overlapped}, the step retried ${retried} times and passed its time bound ${timedOut} times, ${stranded} rows stranded`,
    );
    gate.check(overlapped > 0, "no push committed inside a step, so nothing was tried");
    gate.check(stranded === 0, `${stranded} rows stranded by a settle's empty fold`);
  }

  async purge(): Promise<void> {
    const { gate } = this;
    const author = await gate.note();
    await author.send([author.whole("to go")]);
    await gate.idle();
    await author.catchUp();
    const held = author.whole("in flight");
    await gate.hosted.mutation(remove, { id: author.id });
    await gate.idle();
    for (let at = 0; at < 200; at += 1) {
      if ((await gate.hosted.query(collected, { field: author.ref })) as boolean) break;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    const [answer] = await author.send([held]);
    print(
      `  a record reaching a collected row: ${answer?.outcome} ${canonicalJson((answer?.error ?? null) as Value)}`,
    );
    gate.check(
      answer?.outcome === "rejected",
      `a record past a collected row answered ${answer?.outcome}`,
    );
    await gate.idle();
    gate.check(
      (await gate.hosted.query(collected, { field: author.ref })) === true,
      "a record past a collected row started it again",
    );

    const racing = await gate.note();
    await racing.send([racing.whole("to go")]);
    await gate.idle();
    await racing.catchUp();
    const job: unknown = await gate.hosted.mutation(hold, { field: racing.ref });
    const [logged] = await racing.send([racing.whole("logged before the delete")]);
    await gate.hosted.mutation(remove, { id: racing.id });
    print(`  a row logged, then its row deleted with the settle held: ${logged?.outcome}`);
    await gate.hosted
      .mutation(release, {
        job,
        table: racing.table,
        rowId: racing.id,
        field: racing.field,
        ref: racing.ref,
      })
      .catch(() => null);
    await gate.idle();
    let gone = false;
    for (let at = 0; at < 200 && !gone; at += 1) {
      gone = (await gate.hosted.query(collected, { field: racing.ref })) as boolean;
      if (!gone) await new Promise((resolve) => setTimeout(resolve, 50));
    }
    gate.check(gone, "the deleted row's field stayed");
  }

  /** {@link Unplaced}, {@link Carried}, {@link Feed}, {@link Exit} */
  async naming(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    await a.send([a.whole("base")]);
    await gate.idle();
    await a.catchUp();
    const b = new Author(gate, a.id, a.cap, a.table, a.field);
    await b.catchUp();
    await a.grant();
    await b.grant();
    const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
    const owned = (await gate.hosted.query(control, { field: a.ref })) as Owned | null;
    const [deferred] = await a.send([a.whole("base, from a", "naming-run")]);
    print(`  a's rendering row, its settle held: ${deferred?.outcome}`);
    const bound = (record: Record<string, unknown>): Record<string, unknown> => ({
      ...record,
      fields: (record.fields as Record<string, unknown>[]).map((held) => ({
        ...held,
        cap: b.cap,
        upTo: b.upTo,
      })),
    });
    await b.grant();
    const [first] = await b.send([
      bound(
        b.record(
          "notes:set",
          () => ({ id: b.id, plain: "b's head" }),
          () => [],
          "a digest no row of it matches",
        ),
      ),
    ]);
    const named = first?.fields?.find(({ field }) => field === a.ref);
    print(
      `  b's Head: ${first?.outcome}, its answer carries ${named?.carried?.length ?? 0} rows, b holds "${b.text}"`,
    );
    gate.check(
      (named?.carried?.length ?? 0) === 0,
      "a Head at its own view carries a row its frontier does not name",
    );
    await b.catchUp();
    print(`  b's feed before the settle runs: "${b.text}"`);
    gate.check(b.text.includes("from a"), "b's feed did not deliver a's rendered row");
    await gate.idle();
    const unsettled = (await gate.hosted.query(control, { field: a.ref })) as Owned | null;
    print(
      `  the control at the hold: term ${owned?.term}, job ${owned?.job}; once every wake ran: term ${unsettled?.term}, job ${unsettled?.job}`,
    );
    gate.check(
      owned?.job !== undefined && unsettled?.term === owned.term && unsettled.job === owned.job,
      `a's row was settled when b read it: a wake folded past the held owner, term ${owned?.term} to ${unsettled?.term}`,
    );
    const [written] = await b.send([bound(b.whole(`${b.text}!`, "naming-run"))]);
    print(
      `  b's rendering record, whose frontier names a's unsettled row: ${written?.outcome} ${canonicalJson((written?.error ?? null) as Value)}`,
    );
    gate.check(
      written?.outcome === "merge",
      `a rendering record naming a carried row answered ${written?.outcome}`,
    );
    const reader = new Author(gate, a.id, a.cap, a.table, a.field);
    await reader.catchUp();
    print(`  a reader's feed before the settle runs: "${reader.text}"`);
    await gate.hosted.mutation(release, {
      job,
      table: a.table,
      rowId: a.id,
      field: a.field,
      ref: a.ref,
    });
    await gate.idle();
    for (const held of [a, b, reader]) await held.catchUp();
    const value = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    print(
      `  the row holds "${value?.plain}", a "${a.text}", b "${b.text}", reader "${reader.text}"`,
    );
    for (const [who, held] of [
      ["a", a],
      ["b", b],
      ["reader", reader],
    ] as const)
      gate.check(value?.plain === held.text, `the row and ${who} differ`);
  }

  /** {@link Unshown} */
  async cascade(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    const base = "x".repeat(990_000);
    await a.send([a.whole(base)]);
    await gate.idle();
    await a.catchUp();
    const c = new Author(gate, a.id, a.cap, a.table, a.field);
    await c.catchUp();
    const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
    await c.send([c.whole(`${"c".repeat(40_000)}${base}`)]);
    const grown = `${base}${"a".repeat(40_000)}`;
    const answers = await a.send([a.whole(grown), a.whole(`${grown}z`)]);
    print(
      `  a's two rows, the second anchored in the first: ${answers.map(({ outcome }) => outcome).join(",")}`,
    );
    await gate.hosted.mutation(release, {
      job,
      table: a.table,
      rowId: a.id,
      field: a.field,
      ref: a.ref,
    });
    await gate.idle();
    const fresh = new Author(gate, a.id, a.cap, a.table, a.field);
    for (const held of [a, c, fresh]) await held.catchUp();
    const value = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    const failure = (await gate.hosted.query(control, { field: a.ref })) as { failure?: string };
    print(
      `  flipped ${[...fresh.flipped].map((dot) => (dot.startsWith(a.writer.hex) ? `a:${dot.split(":")[1]}` : "c")).join(",")}; the row holds ${value?.plain?.length} scalars; failure ${failure.failure ?? "none"}`,
    );
    gate.check(failure.failure === undefined, `the field wedged: ${failure.failure}`);
    for (const [who, held] of [
      ["a", a],
      ["c", c],
      ["a feed from null", fresh],
    ] as const)
      gate.check(value?.plain === held.text, `the row and ${who} differ`);
  }

  async churn(): Promise<void> {
    const { gate } = this;
    for (const [label, size] of [
      ["n", 100],
      ["10n", 1000],
    ] as const) {
      const field = schema.analysis.storeSchema.tables
        .find(({ name }) => name === "kinds")
        ?.mergeFields?.find(({ field: named }) => named === "map");
      if (field === undefined) throw new Error("no map field");
      const id = String(await gate.hosted.mutation(seedKinds, { run: `churn-${label}` }));
      await gate.idle();
      const author = new Author(gate, id, undefined, "kinds", "map", Kinds.of(field));
      await author.catchUp();
      for (let at = 0; at < size; at += 50) {
        const records = [];
        for (let k = 0; k < 50; k += 1) records.push(author.put({ a: at + k }));
        await author.send(records);
      }
      await gate.idle();
      await author.catchUp();
      const merged = await gate.spent(async () => {
        await author.send([author.put({ a: -1 })]);
        await gate.idle();
      });
      print(`  ${label}: one key rewritten ${size} times; a merge and its settle`);
      FieldLog.table(merged);
      await author.catchUp();
      const head = await gate.spent(async () => {
        const [answer] = await author.send([
          author.record(
            "kinds:put",
            () => ({ id, field: "map", value: { a: -2 } }),
            () => [],
            "a digest no row of it matches",
          ),
        ]);
        gate.check(answer?.outcome === "head", `a Head answered ${answer?.outcome}`);
        await gate.idle();
      });
      print(`  ${label}: a Head over it`);
      FieldLog.table(head);
    }
  }

  async dead(): Promise<void> {
    const { gate } = this;
    for (const [label, size] of [
      ["n", 100],
      ["10n", 1000],
    ] as const) {
      const field = schema.analysis.storeSchema.tables
        .find(({ name }) => name === "kinds")
        ?.mergeFields?.find(({ field: named }) => named === "set");
      if (field === undefined) throw new Error("no set field");
      const id = String(await gate.hosted.mutation(seedKinds, { run: `dead-${label}` }));
      await gate.idle();
      const author = new Author(gate, id, undefined, "kinds", "set", Kinds.of(field));
      await author.catchUp();
      for (let at = 0; at < size; at += 50) {
        const records = [];
        for (let k = 0; k < 50; k += 1) records.push(author.put([at + k]));
        await author.send(records);
      }
      await gate.idle();
      await author.catchUp();
      const merged = await gate.spent(async () => {
        await author.send([author.put([-1])]);
        await gate.idle();
      });
      print(`  ${label}: ${size} members removed; a merge and its settle`);
      FieldLog.table(merged);
      await author.catchUp();
      const head = await gate.spent(async () => {
        await author.send([
          author.record(
            "kinds:put",
            () => ({ id, field: "set", value: [-2] }),
            () => [],
            "a digest no row of it matches",
          ),
        ]);
        await gate.idle();
      });
      print(`  ${label}: a Head over it`);
      FieldLog.table(head);
      await author.catchUp();
      const adopted = await gate.spent(async () => {
        await gate.hosted.mutation(makeFunctionReference<"mutation">("fieldlog:outsideKind"), {
          id,
          fields: { set: [-3] },
        });
        await gate.hosted.mutation(makeFunctionReference<"mutation">("fieldlog:kick"), {
          table: "kinds",
          rowId: id,
          field: "set",
          ref: author.ref,
        });
        await gate.idle();
      });
      print(`  ${label}: an outside write adopted`);
      FieldLog.table(adopted);
    }
  }

  async open(): Promise<void> {
    const { gate } = this;
    const runtime = new Author(gate, "", undefined).batch([]).request.runtime;
    for (const count of [64, 128, 320, 640, 1280]) {
      const run = `open-${count}-${Date.now()}`;
      for (let at = 0; at < count; at += 64)
        await gate.hosted.mutation(makeFunctionReference<"mutation">("notes:seed"), {
          run,
          count: Math.min(64, count - at),
        });
      await gate.idle();
      const spent = await gate.spent(async () => {
        await gate.hosted.query(pull, {
          request: {
            kind: "open",
            runtime,
            functionName: "notes:titled",
            args: { run, paginationOpts: { numItems: count, cursor: null } },
          },
        });
      });
      const held = spent.get("embedded:pull");
      print(
        `  ${count} rows: open reads ${held?.documents} documents, ${held?.bytes} bytes, ${(held?.documents ?? 0) - count} above the rows`,
      );
    }
  }

  async backlog(): Promise<void> {
    const { gate } = this;
    for (const [label, size] of [
      ["n", 100],
      ["10n", 1000],
    ] as const) {
      const a = await gate.note();
      await a.send([a.whole("base")]);
      await gate.idle();
      await a.catchUp();
      const reader = new Author(gate, a.id, a.cap, a.table, a.field);
      await reader.catchUp();
      const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
      let text = a.text;
      for (let at = 0; at < size; at += 50) {
        const records = [];
        for (let k = 0; k < 50; k += 1) {
          text += "t";
          records.push(a.whole(text));
        }
        await a.send(records);
      }
      await reader.grant();
      const spent = await gate.spent(async () => {
        await reader.catchUp();
      });
      print(`  ${label}: ${size} rows unshown behind a held settle; a feed reads, returning none`);
      FieldLog.table(spent);
      await gate.hosted.mutation(release, {
        job,
        table: a.table,
        rowId: a.id,
        field: a.field,
        ref: a.ref,
      });
      await gate.idle();
    }
    const a = await gate.note();
    await a.send([a.whole("base")]);
    await gate.idle();
    await a.catchUp();
    const other = new Author(gate, a.id, a.cap, a.table, a.field);
    await other.catchUp();
    const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
    await other.send([other.whole("base, held")]);
    for (let at = 0; at < 40; at += 1)
      await a.send([a.whole(String.fromCharCode(97 + (at % 26)).repeat(64_000), "backlog")]);
    await a.grant();
    let cursor: unknown = null;
    let reads = 0;
    for (let more = true; more && reads < 8; reads += 1) {
      const answer = (await gate.hosted.query(pull, {
        request: {
          kind: "feed",
          runtime: a.batch([]).request.runtime,
          fields: [{ field: a.ref, cursor, cap: a.cap, upTo: a.upTo }],
        },
      })) as { tails: { rows: unknown[]; more: boolean; cursor: unknown }[] };
      const [tail] = answer.tails;
      print(`  read ${reads}: ${tail?.rows.length} rows, more ${tail?.more}`);
      cursor = tail?.cursor ?? null;
      more = tail?.more === true;
    }
    gate.check(reads < 8, "a feed says more with a cursor that cannot move: its device spins");
    await gate.hosted.mutation(release, {
      job,
      table: a.table,
      rowId: a.id,
      field: a.field,
      ref: a.ref,
    });
    await gate.idle();
    const reader = new Author(gate, a.id, a.cap, a.table, a.field);
    await reader.catchUp();
    await a.catchUp();
    const value = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    gate.check(
      value?.plain === reader.text,
      "after the settle, the row and a feed from null differ",
    );
    gate.check(value?.plain === a.text, "after the settle, the row and the writer differ");
  }

  async behind(): Promise<void> {
    const { gate } = this;
    for (const [label, size] of [
      ["n", 100],
      ["10n", 1000],
      ["past the read bound", 12_000],
    ] as const) {
      const a = await gate.note();
      await a.send([a.whole("base")]);
      await gate.idle();
      await a.catchUp();
      const offline = new Author(gate, a.id, a.cap, a.table, a.field);
      await offline.catchUp();
      let text = a.text;
      for (let at = 0; at < size; at += 50) {
        const records = [];
        for (let k = 0; k < 50; k += 1) {
          text += "t";
          records.push(a.whole(text));
        }
        await a.send(records);
      }
      await gate.idle();
      const spent = await gate.spent(async () => {
        const [answer] = await offline.send([offline.whole("base, offline")]);
        print(
          `  ${label}: a push ${size} rows behind answered ${answer?.outcome} ${canonicalJson((answer?.error ?? null) as Value)}`,
        );
        await gate.idle();
      });
      FieldLog.table(spent);
    }
  }

  async writers(): Promise<void> {
    const { gate } = this;
    for (const [label, size] of [
      ["n", 10],
      ["10n", 100],
    ] as const) {
      const a = await gate.note();
      await a.send([a.whole("base")]);
      await gate.idle();
      await a.catchUp();
      let text = a.text;
      for (let at = 0; at < size; at += 1) {
        const other = new Author(gate, a.id, a.cap, a.table, a.field);
        await other.catchUp();
        text = `${other.text}w`;
        await other.send([other.whole(text)]);
        await gate.idle();
      }
      await a.catchUp();
      const spent = await gate.spent(async () => {
        await a.send([a.whole(`${a.text}!`)]);
        await gate.idle();
      });
      print(`  ${label}: a push and its settle on a field ${size} writers wrote`);
      FieldLog.table(spent);
      const fed = await gate.spent(async () => {
        await a.catchUp();
      });
      FieldLog.table(fed);
    }
  }

  /** {@link Moved} */
  async lifetime(): Promise<void> {
    const { gate } = this;
    const SPREAD = 32;
    const GROUP = 10;
    const FRONTIER_VIEWS = 3;
    const a = await gate.note();
    await a.send([a.whole("abcdefghij".repeat(30_000))]);
    await gate.idle();
    await a.catchUp();
    const root = async (): Promise<{ bytes: number; docs: number }> => {
      const spent = await gate.spent(async () => {
        await gate.hosted.query(kept, { field: a.ref });
      });
      const read = spent.get("sequencer:kept");
      return { bytes: read?.bytes ?? 0, docs: read?.documents ?? 0 };
    };
    const spread = async (): Promise<{ outcome?: string } | undefined> => {
      const length = a.text.length;
      const other = new Author(gate, a.id, a.cap, a.table, a.field);
      other.fold = Fold.decode(a.kind, Fold.TOP, a.fold.encode());
      const edits = Array.from({ length: SPREAD }, (_, at): Edit => ({
        path: [],
        change: { kind: "insert", rank: Math.floor((at * length) / SPREAD) + at, text: "w" },
      }));
      const [answer] = await other.send([other.edits(edits)]);
      return answer;
    };
    const fold = async (): Promise<Folds> =>
      folded(
        await gate.traced(async () => {
          await spread();
        }),
      );
    const measured = new Map<number, { bytes: number; docs: number }>();
    const folds = new Map<number, Folds>();
    let refused = 0;
    for (let writers = 0; writers < 1000; writers += GROUP) {
      const answers = await Promise.all(Array.from({ length: GROUP }, spread));
      refused += answers.filter((answer) => answer?.outcome !== "merge").length;
      await a.catchUp();
      const reached = writers + GROUP;
      if (reached % 100 === 0) await gate.idle();
      if (reached === 100 || reached === 1000) {
        measured.set(reached, await root());
        folds.set(reached, await fold());
        await a.catchUp();
      }
    }
    const small = measured.get(100);
    const large = measured.get(1000);
    const [few, many] = [folds.get(100), folds.get(1000)];
    if (small === undefined || large === undefined || few === undefined || many === undefined)
      throw new Error("lifetime: no measurement");
    const flipped = a.flipped.size;
    const perWriter = (large.bytes - small.bytes) / 900;
    const views = FRONTIER_VIEWS * 22;
    const factor = Math.log2(1000) / Math.log2(100);
    print(
      `  root, rendered and control: ${small.bytes} bytes (${small.docs} docs) at 100 writers, ${large.bytes} (${large.docs}) at 1,000 (${(large.bytes / Math.max(1, small.bytes)).toFixed(2)}x); ${perWriter.toFixed(1)} bytes per writer against the frontier views' ${views}; ${refused} records not merged; ${flipped} rows flipped`,
    );
    print(
      `  a 1-row slice's fold: ${few.queries} queries, ${few.documents} documents (${few.folds} folds) at 100 writers, ${many.queries} queries, ${many.documents} documents (${many.folds} folds) at 1,000 (${(many.queries / Math.max(1, few.queries)).toFixed(2)}x, log factor ${factor.toFixed(2)})`,
    );
    gate.check(refused === 0, `lifetime: ${refused} of 1,000 writers' records not merged`);
    gate.check(flipped === 0, `lifetime: ${flipped} of 1,000 writers' rows flipped`);
    gate.check(
      few.folds > 0 && many.queries <= few.queries * factor,
      `lifetime: a 1-row slice's fold makes ${many.queries} queries at 1,000 writers, past ${few.queries} at 100 times the log factor ${factor.toFixed(2)}`,
    );
    gate.check(
      perWriter <= views + 8,
      `lifetime: the root grows ${perWriter.toFixed(1)} bytes per lifetime writer, past the frontier views' ${views}`,
    );
    await gate.converged(a, "lifetime");
  }

  /** {@link Split}, {@link Settled} */
  async tipped(): Promise<void> {
    const { gate } = this;
    const PAGES = 36;
    const PAGE = 16_384;
    const FILL = 254;
    const GROUP = 10;
    const a = await gate.note();
    await a.send([a.whole("abcdefghij".repeat((PAGES * PAGE) / 10))]);
    await gate.idle();
    await a.catchUp();
    const base = a.fold.encode();
    const write = async (): Promise<{ outcome?: string } | undefined> => {
      const other = new Author(gate, a.id, a.cap, a.table, a.field);
      other.fold = Fold.decode(a.kind, Fold.TOP, base);
      const edits = Array.from({ length: PAGES }, (_, at): Edit => ({
        path: [],
        change: { kind: "insert", rank: at * PAGE + 100 + at, text: "w" },
      }));
      const [answer] = await other.send([other.edits(edits)]);
      return answer;
    };
    let refused = 0;
    for (let written = 0; written < FILL; written += GROUP) {
      const answers = await Promise.all(
        Array.from({ length: Math.min(GROUP, FILL - written) }, write),
      );
      refused += answers.filter((answer) => answer?.outcome !== "merge").length;
    }
    await gate.idle();
    const tip = folded(
      await gate.traced(async () => {
        const answer = await write();
        if (answer?.outcome !== "merge") refused += 1;
      }),
    );
    await a.catchUp();
    print(
      `  ${FILL} rows each one run in ${PAGES} pages of ${PAGE} scalars, filling each to ${FILL + 2} runs: the tipping row's settle ran ${tip.folds} folds, the most ${tip.queries} queries and ${tip.documents} documents; ${refused} records not merged; ${a.flipped.size} rows flipped`,
    );
    gate.check(refused === 0, `tipped: ${refused} records not merged`);
    gate.check(a.flipped.size === 0, `tipped: ${a.flipped.size} rows flipped`);
    await gate.converged(a, "tipped");
  }

  async #keys(ref: string): Promise<Keys> {
    const mine = (docs: Record<string, unknown>[]) => docs.filter(({ field }) => field === ref);
    const [ids, nodes, pages, roots] = await Promise.all([
      table("fieldIds"),
      table("fieldNodes"),
      table("fieldPages"),
      table("fieldRoots"),
    ]);
    const bodies = new Map(
      mine(pages).map((page) => [String(page._id), String(page.body)] as const),
    );
    const leaf = new Map<string, string>();
    const containers = mine(roots).flatMap(({ containers: held }) =>
      Array.isArray(held) ? held : [],
    );
    for (const holder of [...mine(nodes), ...containers] as {
      entries?: { k: string; id: string }[];
    }[])
      for (const { k, id } of holder.entries ?? []) if (bodies.has(id)) leaf.set(k, id);
    const rowsAt = new Map<string, number>();
    for (const { k } of mine(ids) as { k: string }[]) rowsAt.set(k, (rowsAt.get(k) ?? 0) + 1);
    const runsOf = new Map<string, number>();
    for (const [k, id] of leaf) runsOf.set(k, Fragment.load([bodies.get(id) ?? ""]).runs.length);
    let [most, runsThere, over, unplaced] = [0, 0, 0, 0];
    for (const [k, rows] of rowsAt) {
      const runs = runsOf.get(k);
      if (runs === undefined) unplaced += 1;
      else if (rows > runs) over += 1;
      if (rows > most) [most, runsThere] = [rows, runs ?? 0];
    }
    return {
      pages: leaf.size,
      rows: mine(ids).length,
      most,
      runsThere,
      runs: Math.max(0, ...runsOf.values()),
      over,
      unplaced,
    };
  }

  /** {@link Filed}, {@link Split} */
  async keyed(): Promise<void> {
    const { gate } = this;
    const BATCH = 10;
    const BOUND = 256;
    const sample = async (a: Author, seen: Keys[]): Promise<void> => {
      await gate.idle();
      seen.push(await this.#keys(a.ref));
    };
    const outcome = new Map<
      number,
      { most: number; runsThere: number; runs: number; pages: number; rows: number }
    >();
    for (const batches of [10, 100]) {
      const a = await gate.note();
      await a.send([a.whole("abcdefghij".repeat(100))]);
      await gate.idle();
      await a.catchUp();
      const typist = new Author(gate, a.id, a.cap, a.table, a.field);
      const seen: Keys[] = [];
      let refused = 0;
      const send = async (author: Author, edits: Edit[]): Promise<void> => {
        const [answer] = await author.send([author.edits(edits)]);
        if (answer?.outcome !== "merge") refused += 1;
      };
      const from = (): Author => {
        const other = new Author(gate, a.id, a.cap, a.table, a.field);
        other.fold = Fold.decode(a.kind, Fold.TOP, a.fold.encode());
        return other;
      };
      for (let batch = 0; batch < batches; batch += 1) {
        const length = a.text.length;
        await Promise.all(
          Array.from({ length: BATCH - 2 }, async (_, at) => {
            const rank = (batch * 131 + at * 977) % (length + 1);
            await send(from(), [{ path: [], change: { kind: "insert", rank, text: "w" } }]);
          }),
        );
        await typist.catchUp();
        const last = typist.text.lastIndexOf("T");
        await send(typist, [{ path: [], change: { kind: "insert", rank: last + 1, text: "T" } }]);
        await a.catchUp();
        const gone = a.text.indexOf("w", (batch * 37) % Math.max(1, a.text.length));
        if (gone >= 0)
          await send(from(), [{ path: [], change: { kind: "delete", rank: gone, len: 1 } }]);
        if (batch % 10 === 9) {
          await typist.catchUp();
          const first = typist.text.indexOf("T");
          let len = 0;
          while (typist.text[first + len] === "T") len += 1;
          if (first >= 0)
            await send(typist, [{ path: [], change: { kind: "delete", rank: first, len } }]);
        }
        await a.catchUp();
        if (batch % 10 === 9) await gate.idle();
        if (batches > 10 && batch % 25 === 24) await sample(a, seen);
      }
      if (seen.length === 0 || batches === 10) await sample(a, seen);
      const worst = seen.reduce((top, held) => (held.most > top.most ? held : top));
      const over = seen.reduce((sum, held) => sum + held.over, 0);
      const unplaced = seen.reduce((sum, held) => sum + held.unplaced, 0);
      outcome.set(batches * BATCH, worst);
      print(
        `  ${batches * BATCH} edits: ${seen.length} samples; at the worst the most rows at a key ${worst.most} against ${worst.runsThere} runs on that page (the most runs on any page ${worst.runs}, ${worst.pages} pages, ${worst.rows} rows); ${over} keys with more rows than runs, ${unplaced} keys no page holds; ${refused} records not merged; ${a.flipped.size} rows flipped`,
      );
      gate.check(
        over === 0,
        `keyed: ${over} keys at ${batches * BATCH} edits hold more fieldIds rows than their page's runs`,
      );
      gate.check(
        unplaced === 0,
        `keyed: ${unplaced} keys at ${batches * BATCH} edits hold rows and no page`,
      );
      gate.check(
        worst.most <= BOUND,
        `keyed: ${worst.most} rows at one key at ${batches * BATCH} edits, past ${BOUND} (twice a chunk's runs)`,
      );
      gate.check(refused === 0, `keyed: ${refused} records not merged`);
      await gate.converged(a, "keyed");
    }
    const [few, many] = [outcome.get(100), outcome.get(1000)];
    if (few === undefined || many === undefined) throw new Error("keyed: no measurement");
    print(
      `  the most rows at a key: ${few.most} at 100 edits, ${many.most} at 1,000 (${(many.most / Math.max(1, few.most)).toFixed(2)}x); the most runs on a page: ${few.runs} and ${many.runs}; pages ${few.pages} and ${many.pages}; rows ${few.rows} and ${many.rows}`,
    );
    gate.check(
      many.most - few.most <= many.runs - few.runs || many.most <= few.runs,
      `keyed: the most rows at a key grew ${few.most} to ${many.most} while the most runs on a page grew ${few.runs} to ${many.runs}`,
    );
  }

  async #lost(text: string, secret: string): Promise<Note & { carol: Caller; writes: Author }> {
    const note = await this.#note(text);
    const carol = await new Caller(this.gate.url, "carol", this.gate.epoch).open();
    await this.#alice.hosted.mutation(give, { id: note.id, to: "carol" });
    await this.gate.idle();
    const now = await carol.grant("guarded:read", note.id);
    const writes = carol.author(note.id, now);
    await writes.catchUp();
    const [answer] = await writes.send([this.#written(writes, secret)]);
    this.gate.check(answer?.outcome === "merge", `carol's write answered ${answer?.outcome}`);
    await this.gate.idle();
    await writes.catchUp();
    return { ...note, carol, writes };
  }

  async #read(what: string, note: Note, opened: unknown): Promise<string> {
    const { cap, upTo } = (typeof opened === "string" ? {} : opened) as {
      cap?: string;
      upTo?: bigint;
    };
    if (cap === undefined) {
      print(
        `  ${what}: no capability answered ${typeof opened === "string" ? opened.slice(0, 80) : ""}`,
      );
      return "";
    }
    const tail = await this.#alice.feed(note.ref, cap, upTo);
    const text = typeof tail === "string" ? tail : inserted(tail);
    print(
      `  ${what}: bound ${upTo === note.grant.upTo ? "as held" : "later"}, the feed reads "${text.slice(0, 70)}"`,
    );
    return text;
  }

  async reopen(): Promise<void> {
    const { gate } = this;
    const secret = "before, then carol's secret";
    const note = await this.#lost("before", secret);
    const held = await this.#alice.feed(note.ref, note.grant.cap, note.grant.upTo);
    print(`  her old capability alone reads "${typeof held === "string" ? held : inserted(held)}"`);
    const bare = await this.#read(
      "an open with no digest",
      note,
      await this.#alice.seed(note.id, note.grant),
    );
    gate.check(!bare.includes("secret"), `an open with no digest read ${bare}`);
    const stale = await this.#read(
      "an open with the digest she holds",
      note,
      await this.#alice.seed(note.id, note.grant, "before"),
    );
    gate.check(!stale.includes("secret"), `an open with a stale digest read ${stale}`);
    const guessed = await this.#read(
      "an open with the digest of the current value",
      note,
      await this.#alice.seed(note.id, note.grant, secret),
    );
    print(`  (she could only send that digest by already knowing the value)`);
    gate.check(!guessed.includes("carol's second"), "a guess read more than the guess");

    const undone = await this.#lost("before", "before, carol's secret");
    const back = undone.writes;
    await back.send([this.#written(back, "before")]);
    await gate.idle();
    const after = await this.#read(
      "an undo: the digest she holds is current again",
      undone,
      await this.#alice.seed(undone.id, undone.grant, "before"),
    );
    gate.check(
      !after.includes("secret"),
      `after an undo, her open read what carol wrote: ${after}`,
    );

    const unstarted = String(await this.#alice.hosted.mutation(create, {}));
    const cap = await this.#alice.grant("guarded:read", unstarted);
    await this.#alice.hosted.mutation(outside, { id: unstarted, plain: "imported" });
    await this.#alice.hosted.mutation(give, { id: unstarted, to: "carol" });
    await gate.idle();
    await this.#alice.hosted.mutation(outside, { id: unstarted, plain: "carol's imported secret" });
    await gate.idle();
    const seeded = await this.#alice.seed(unstarted, cap);
    const { cap: fresh, upTo } = (typeof seeded === "string" ? {} : seeded) as {
      cap?: string;
      upTo?: bigint;
    };
    const tail =
      fresh === undefined
        ? "refused"
        : await this.#alice.feed(Lineage.ref(TABLE, unstarted, FIELD), fresh, upTo);
    const unstartedText = typeof tail === "string" ? tail : inserted(tail);
    print(`  a removed holder's no-digest open of an unstarted field reads "${unstartedText}"`);
    gate.check(
      !unstartedText.includes("secret"),
      `a no-digest open seeded and read ${unstartedText}`,
    );
  }

  async oracle(): Promise<void> {
    const { gate } = this;
    const note = await this.#note("a guessable value");
    const named = async (rowId: string, digestOf: Value): Promise<string> => {
      const answer = await this.#bob.seed(rowId, { cap: undefined, upTo: undefined }, digestOf);
      return typeof answer === "string"
        ? `refused ${answer.slice(0, 50)}`
        : `answered ${canonicalJson((answer.cap ?? null) as Value)}`;
    };
    const right = await named(note.id, "a guessable value");
    const wrong = await named(note.id, "another value");
    const stray = String(await this.#alice.hosted.mutation(create, {}));
    await gate.hosted.mutation(remove, { id: stray });
    const absent = await named(stray, "anything");
    print(`  a right guess: ${right}\n  a wrong guess: ${wrong}\n  a deleted row: ${absent}`);
    gate.check(right === wrong, "an open with no capability tells a right guess from a wrong one");
    gate.check(
      right === absent,
      "an open with no capability tells a row that exists from one that does not",
    );
  }

  async shown(): Promise<void> {
    const { gate } = this;
    const note = await this.#lost("before", "before, then carol's secret");
    const answer = (await this.#alice.hosted.query(pull, {
      request: {
        kind: "feed",
        runtime: {
          schemaHash: "",
          moduleGraphHash: "",
          contractId: note.author.batch([]).request.runtime.contractId,
        },
        fields: [{ field: note.ref, cursor: null, cap: note.grant.cap, upTo: note.grant.upTo }],
      },
    })) as { tails: { shown?: ArrayBuffer }[] };
    const [tail] = answer.tails;
    const shown = tail?.shown?.byteLength ?? 0;
    const writer = note.writes.writer.hex;
    const hex = tail?.shown === undefined ? "" : Buffer.from(tail.shown).toString("hex");
    print(
      `  the stale capability's answer holds shown of ${shown} bytes; names carol's writer: ${hex.includes(writer)}`,
    );
    gate.check(!hex.includes(writer), "a stale capability's answer names a writer of a later row");
  }

  async unrendered(): Promise<void> {
    const { gate } = this;
    const note = await this.#note("before");
    const carol = await new Caller(gate.url, "carol", gate.epoch).open();
    const { id, ref } = note;
    await this.#alice.hosted.mutation(give, { id, to: "carol" });
    await gate.idle();
    const now = await carol.grant("guarded:read", id);
    const writes = carol.author(id, now);
    await writes.catchUp();
    await carol.hosted.mutation(give, { id, to: "alice" });
    await gate.idle();
    const job: unknown = await gate.hosted.mutation(hold, { field: ref });
    await writes.grant().catch(() => null);
    const [written] = await writes.send([
      writes.record(
        "notes:set",
        () => ({ id, plain: "before, unrendered secret" }),
        (frontier, counter, clock) =>
          writes.fold.write(
            frontier,
            [writes.writer, counter],
            [writes.writer, clock],
            "before, unrendered secret",
          ),
        "before, unrendered secret",
      ),
    ]);
    print(`  a row committed, its settle held: ${written?.outcome}`);
    const page = await this.#alice.grant("guarded:read", id);
    const before = await this.#alice.feed(ref, page.cap, page.upTo);
    print(
      `  a page at S after it: ${canonicalJson((page.held ?? null) as Value)}; the feed at S: "${typeof before === "string" ? before : inserted(before)}"`,
    );
    await this.#alice.hosted.mutation(give, { id, to: "carol" });
    await gate.hosted.mutation(release, { job, table: TABLE, rowId: id, field: FIELD, ref });
    await gate.idle();
    const after = await this.#alice.feed(ref, page.cap, page.upTo);
    print(
      `  access lost, the settle released; the same capability reads "${typeof after === "string" ? after : inserted(after)}"`,
    );
  }

  async history(): Promise<void> {
    const { gate } = this;
    const note = await this.#note("alice's old draft");
    const { author, id, ref } = note;
    await author.catchUp();
    await author.send([this.#written(author, "published")]);
    await gate.idle();
    await this.#alice.hosted.mutation(give, { id, to: "bob" });
    await gate.idle();
    const page = await this.#bob.grant("guarded:read", id);
    print(`  bob's page holds ${canonicalJson((page.held ?? null) as Value)}`);
    const tail = await this.#bob.feed(ref, page.cap, page.upTo);
    print(`  bob's feed from null reads "${typeof tail === "string" ? tail : inserted(tail)}"`);
  }

  async columns(): Promise<void> {
    await this.#open();
    const note = await this.#note("alice's text");
    const run = (await this.gate.hosted.query(row, { id: note.id })) as { run?: string };
    for (const [name, args] of [
      ["guarded:hidden", { id: note.id }],
      ["guarded:read", { id: note.id }],
    ] as const) {
      const answer = await this.#bob.hosted
        .query(pull, {
          request: {
            kind: "open",
            runtime: note.author.batch([]).request.runtime,
            functionName: name,
            args,
          },
        })
        .catch((error: unknown) => ({ pages: [], error: String(error).slice(0, 80) }));
      const changes = (
        answer as {
          pages: {
            changes?: { rowId: string; fields?: Record<string, unknown>; lazy?: unknown }[];
            result?: unknown;
          }[];
        }
      ).pages.flatMap(({ changes: held }) => held ?? []);
      print(`  ${name} as bob, who gets null or a refusal: ${changes.length} rows`);
      for (const { fields, lazy } of changes)
        print(
          `    fields ${canonicalJson((fields ?? null) as Value)} lazy ${canonicalJson((lazy ?? null) as Value)}`,
        );
      if (changes.some(({ fields }) => fields?.run === run.run))
        print(`    remaining: ${name} gave bob the column it read to refuse him`);
    }
    const { gate } = this;
    const [id] = (await gate.hosted.mutation(makeFunctionReference<"mutation">("notes:seed"), {
      run: "columns",
      count: 1,
    })) as string[];
    await gate.idle();
    const page = await this.#bob.hosted.query(pull, {
      request: {
        kind: "open",
        runtime: note.author.batch([]).request.runtime,
        functionName: "notes:ids",
        args: { run: "columns", paginationOpts: { numItems: 4, cursor: null } },
      },
    });
    const held = (
      page as {
        pages: {
          changes?: { rowId: string; fields?: Record<string, unknown>; lazy?: unknown }[];
        }[];
      }
    ).pages.flatMap(({ changes }) => changes ?? []);
    for (const { rowId, fields, lazy } of held)
      if (rowId === id)
        print(
          `  notes:ids, whose handler returns only _id, hands: ${canonicalJson((fields ?? null) as Value)} lazy ${canonicalJson((lazy ?? null) as Value)}`,
        );
  }

  async answer(): Promise<void> {
    await this.#open();
    const note = await this.#note("alice's text the mover never read");
    const bob = this.#bob.author(note.id, { cap: undefined, upTo: undefined });
    const record = bob.record(
      "notes:move",
      () => ({ id: note.id, run: "moved" }),
      () => [],
    );
    const { answers } = (await this.#bob.hosted.mutation(push, bob.batch([record]))) as {
      answers: { outcome: string; rows?: { fields?: Record<string, unknown> }[] }[];
    };
    const [answer] = answers;
    const rows = answer?.rows ?? [];
    print(
      `  bob moves a note he never read: ${answer?.outcome}, its answer holds ${rows.length} rows`,
    );
    for (const held of rows) print(`    ${canonicalJson(held as Value).slice(0, 200)}`);
    if (canonicalJson(rows as Value).includes("never read"))
      print("    remaining: the answer hands its writer a field its handler never read");
  }
}
