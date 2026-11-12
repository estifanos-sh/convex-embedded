import { execFileSync } from "node:child_process";

import type { Value } from "convex/values";
import { makeFunctionReference } from "convex/server";

import { Id, Writer } from "../../src/sequence/id";
import { type Op, Row, Frontier } from "../../src/sequence/fold/row";
import { canonicalJson } from "../../src/lib/hash";
import { record } from "../../src/lib/record";
import { Kinds } from "../../src/server/kinds";
import type { Kind } from "../../src/sequence/schema";
import schema from "../linear/convex/schema";
import { Author, FieldLog } from "./fieldlog";
import type { Carried, Frontier as FrontierLaw } from "../../../../docs/spec/fields/merge.yaml";
import type {
  Collected,
  Dead,
  Owed,
  Released,
  Unshown,
} from "../../../../docs/spec/fields/log.yaml";
import type { Unwritten } from "../../../../docs/spec/fields/kinds.yaml";

const KICKS = 8;
const kick = makeFunctionReference<"mutation">("fieldlog:kick");
const row = makeFunctionReference<"query">("fieldlog:row");
const kindRow = makeFunctionReference<"query">("fieldlog:kind");
const control = makeFunctionReference<"query">("fieldlog:control");
const hold = makeFunctionReference<"mutation">("fieldlog:hold");
const step = makeFunctionReference<"mutation">("fieldlog:step");
const release = makeFunctionReference<"mutation">("fieldlog:release");
const remove = makeFunctionReference<"mutation">("notes:remove");
const outsideDelete = makeFunctionReference<"mutation">("fieldlog:outsideDelete");
const seedKinds = makeFunctionReference<"mutation">("kinds:seed");
const collected = makeFunctionReference<"query">("fieldlog:collected");
const pull = makeFunctionReference<"query">("embedded:pull");
const create = makeFunctionReference<"mutation">("notes:create");
const LIFETIME_TEXT = 64_000;
const RELEASE_TEXT = 400_000;
const PASS_STEPS = 40;
const BURIED = 20_000;

type Fields = { table: string; rowId: string; field: string; row: ArrayBuffer; digest: string }[];

interface FieldAnswer {
  readonly field: string;
  readonly row?: ArrayBuffer;
  readonly carried?: readonly ArrayBuffer[];
  readonly spent?: readonly { readonly writer: ArrayBuffer; readonly counter: number }[];
}

interface Root {
  readonly purging: boolean;
  readonly remainder: number;
  readonly deleted: number;
  readonly pinned: boolean;
  readonly pinners: number;
  readonly floor: string;
}

const random = (length: number): string => {
  let text = "";
  while (text.length < length) text += Math.random().toString(36).slice(2);
  return text.slice(0, length);
};

/** {@link Carried}, {@link FrontierLaw}, {@link Unwritten}, {@link Collected}, {@link Owed}, {@link Unshown}, {@link Dead}, {@link Released} */
export class FieldFinish {
  constructor(private readonly gate: FieldLog) {}

  static sections(gate: FieldLog): readonly (readonly [string, () => Promise<void>])[] {
    const finish = new FieldFinish(gate);
    return [
      ["closed: a row's frontier joins its writer's last row", () => finish.closed()],
      ["carried: an answer carries what its row names", () => finish.carried()],
      ["declared: an empty, an omission, own rows over them", () => finish.declared()],
      ["collect: a deleted row's documents", () => finish.collect()],
      ["owed: a deferred row's plain delete before the show", () => finish.owed()],
      ["overflow: concurrent growth past a document", () => finish.overflow()],
      ["narrowed: an answer carries the rows a narrowing settle holds", () => finish.narrowed()],
      ["unshown: a row a feed delivered never flips", () => finish.unshown()],
      ["lifetime: replaces past 2 MiB of history", () => finish.lifetime()],
      ["pinned: a silent writer holds the floor", () => finish.pinned()],
      ["released: writers catch up inside a pass", () => finish.released()],
      ["silent: a pinner that never writes again", () => finish.silent()],
      ["typing: a lone writer types inside a pass", () => finish.typing()],
      ["costs: each at n and 10n", () => finish.costs()],
      ["hosted: an insert starts no field", () => finish.hosted()],
    ];
  }

  static #bound(record: Record<string, unknown>, author: Author, upTo = author.upTo): void {
    const fields = record.fields as Fields;
    record.fields = fields.map((held) => ({ ...held, cap: author.cap, upTo }));
  }

  static #named(record: Record<string, unknown>, author: Author): void {
    const fields = record.fields as Fields;
    record.fields = fields.map((held) => {
      const { writer, counter, stamp, ops } = Row.decode(new Uint8Array(held.row));
      const frontier = new Frontier([[author.writer, counter - 1]]);
      return {
        ...held,
        row: new Row(writer, counter, stamp, frontier, ops).encode().slice().buffer,
      };
    });
  }

  static #authored(record: Record<string, unknown>, frontier: Frontier): void {
    const fields = record.fields as Fields;
    record.fields = fields.map((held) => {
      const { writer, counter, stamp, ops } = Row.decode(new Uint8Array(held.row));
      return {
        ...held,
        row: new Row(writer, counter, stamp, frontier, ops).encode().slice().buffer,
      };
    });
  }

  static #stripped(record: Record<string, unknown>, writer: string): void {
    const fields = record.fields as Fields;
    record.fields = fields.map((held) => {
      const decoded = Row.decode(new Uint8Array(held.row));
      const frontier = new Frontier(decoded.frontier.entries.filter(([w]) => w.hex !== writer));
      const stripped = new Row(
        decoded.writer,
        decoded.counter,
        decoded.stamp,
        frontier,
        decoded.ops,
      );
      return { ...held, row: stripped.encode().slice().buffer };
    });
  }

  #second(first: Author): Author {
    return new Author(this.gate, first.id, first.cap, first.table, first.field);
  }

  async closed(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    const b = this.#second(a);
    await b.catchUp();
    await b.send([b.whole("from b")]);
    await gate.idle();
    await a.catchUp();
    await a.send([a.whole("from b, a")]);
    await gate.idle();
    const next = a.whole("from b, a two");
    FieldFinish.#stripped(next, b.writer.hex);
    const [answer] = await a.send([next]);
    const standing = answer?.fields?.find(({ field }) => field === a.ref)?.row;
    const named =
      standing === undefined ? 0 : Row.decode(new Uint8Array(standing)).frontier.get(b.writer);
    gate.check(answer?.outcome === "merge", `a stripped frontier answered ${answer?.outcome}`);
    gate.check(named > 0, "the answer's row names the writer the join raised");
    await gate.idle();
    const held = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    gate.check(held?.plain === "from b, a two", `the row holds ${held?.plain}`);
    FieldLog.print(`  ${answer?.outcome}, the answer's frontier names b at ${named}`);
  }

  /**
   * A delete past a bury pass raises the floor, so a writer that never read the field writes below
   * it and its Head stands at what is shown ({@link Dead}): its frontier names the other writer's
   * unsettled rows and the refused row before them.
   */
  async carried(): Promise<void> {
    const { gate } = this;
    const names = (frontier: Frontier): string =>
      frontier.entries.map(([writer, counter]) => `${writer.hex}:${counter}`).join(" ");
    const rowsOf = (named: FieldAnswer | undefined): Row[] =>
      (named?.carried ?? []).map((bytes) => Row.decode(new Uint8Array(bytes)));
    const answered = async (bound: "none" | "old" | "valid"): Promise<FieldAnswer | undefined> => {
      const a = await gate.note();
      const b = this.#second(a);
      await a.send([a.whole("x".repeat(BURIED))]);
      await gate.idle();
      await a.catchUp();
      await a.send([a.whole("base")]);
      await gate.idle();
      for (const held of [a, b]) await held.catchUp();
      const old = a.upTo;
      const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
      const flag = b.record(
        "notes:flag",
        () => ({ run: "carried-flag" }),
        () => [],
      );
      FieldFinish.#bound(flag, b);
      const reader = this.#second(a);
      const answers = [
        ...(await b.send([flag])),
        ...(await b.send([b.whole("base from b", "carried-run")])),
      ];
      if (bound === "valid") await reader.catchUp();
      answers.push(...(await b.send([b.whole("base from b, twice", "carried-run-two")])));
      gate.check(
        answers.map(({ outcome }) => outcome).join(",") === "none,merge,merge",
        `b's refused and rendering rows answered ${answers.map(({ outcome }) => outcome).join(",")}`,
      );
      const fresh = this.#second(a);
      if (bound === "valid") await fresh.grant();
      const head = (plain: string): Record<string, unknown> => {
        const record = fresh.record(
          "notes:set",
          () => ({ id: fresh.id, plain }),
          () => [],
          "a digest no row of it matches",
        );
        if (bound === "valid") FieldFinish.#bound(record, fresh);
        if (bound === "old") FieldFinish.#bound(record, fresh, old);
        return record;
      };
      const [answer] = await fresh.send([head(`head ${bound}`)]);
      gate.check(answer?.outcome === "head", `${bound} answered ${answer?.outcome}`);
      const first = answer?.fields?.find(({ field }) => field === a.ref);
      if (bound === "valid") {
        const rows = rowsOf(first);
        const at = rows.map(({ writer, counter }) => `${writer.hex}:${counter}`).join(",");
        gate.check(
          at === `${b.writer.hex}:2,${b.writer.hex}:3`,
          `a Head below the floor carried ${at}, not b's two unsettled rows in log order`,
        );
        const bare = (first?.spent ?? []).map(
          ({ writer, counter }) => `${new Writer(new Uint8Array(writer)).hex}:${counter}`,
        );
        gate.check(
          bare.join(",") === `${b.writer.hex}:1`,
          `the refused row before them went as ${bare.join(",")}`,
        );
        const standing =
          first?.row === undefined ? undefined : Row.decode(new Uint8Array(first.row));
        gate.check(
          standing?.frontier.get(b.writer) === 3 &&
            rows.map(({ frontier }) => frontier.get(b.writer)).join(",") === "1,2",
          `the carried rows are closed under their frontiers: ${rows.map(({ frontier }) => names(frontier)).join(" | ")}`,
        );
        FieldLog.print(`  the Head's frontier ${names(standing?.frontier ?? new Frontier())}`);
        const naming = head("head naming");
        FieldFinish.#authored(naming, new Frontier([[b.writer, 2]]));
        const [again] = await fresh.send([naming]);
        const next = again?.fields?.find(({ field }) => field === a.ref);
        const later = rowsOf(next).map(({ writer, counter }) => `${writer.hex}:${counter}`);
        gate.check(again?.outcome === "head", `a Head naming b's row 2 answered ${again?.outcome}`);
        gate.check(
          later.join(",") === `${b.writer.hex}:3` && (next?.spent ?? []).length === 0,
          `a Head authored on b's row 2 carried ${later.join(",")} and ${(next?.spent ?? []).length} bare counters, not b's row 3 alone`,
        );
        const own = reader.record(
          "notes:set",
          () => ({ id: reader.id, plain: "head own view" }),
          () => [],
          "a digest no row of it matches",
        );
        FieldFinish.#bound(own, reader);
        const authored = Row.decode(
          new Uint8Array((own.fields as Fields)[0]?.row ?? new ArrayBuffer(0)),
        ).frontier;
        const [read] = await reader.send([own]);
        const kept = read?.fields?.find(({ field }) => field === a.ref);
        const compiled = kept?.row === undefined ? undefined : Row.decode(new Uint8Array(kept.row));
        gate.check(read?.outcome === "head", `a Head above the floor answered ${read?.outcome}`);
        gate.check(
          (kept?.carried ?? []).length === 0 &&
            (kept?.spent ?? []).length === 0 &&
            compiled !== undefined &&
            compiled.frontier.equals(authored) &&
            authored.get(b.writer) === 2,
          `a Head above the floor carried ${(kept?.carried ?? []).length} and stood on ${names(compiled?.frontier ?? new Frontier())}, authored on ${names(authored)}`,
        );
      }
      await gate.hosted.mutation(release, {
        job,
        table: a.table,
        rowId: a.id,
        field: a.field,
        ref: a.ref,
      });
      await gate.idle();
      for (const held of [a, b, fresh]) await held.catchUp();
      const held = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
      gate.check(held?.plain === a.text, `${bound}: the row and the first writer agree`);
      gate.check(held?.plain === b.text, `${bound}: the row and the second writer agree`);
      gate.check(held?.plain === fresh.text, `${bound}: the row and the Head's writer agree`);
      return first;
    };
    const none = await answered("none");
    gate.check(
      none?.carried === undefined && none?.spent === undefined,
      "no capability carries nothing",
    );
    const stale = await answered("old");
    gate.check(
      stale?.carried === undefined && stale?.spent === undefined,
      "a bound before the rows carries none of them",
    );
    const valid = await answered("valid");
    FieldLog.print(
      `  no capability 0 rows, an old bound 0 rows, valid ${valid?.carried?.length ?? 0} rows and ${valid?.spent?.length ?? 0} bare counters`,
    );
  }

  async declared(): Promise<void> {
    const { gate } = this;
    const field = schema.analysis.storeSchema.tables
      .find(({ name }) => name === "kinds")
      ?.mergeFields?.find(({ field: named }) => named === "nested");
    if (field === undefined) throw new Error("no nested field");
    const kind: Kind = Kinds.of(field);
    const steps: readonly (readonly [string, Value])[] = [
      ["a written empty", { list: [] }],
      ["repeated", { list: [] }],
      ["an omission", {}],
      ["own rows", { list: [{ n: 1, v: 1 }] }],
      ["an empty cell beside them", { list: [{ n: 1, v: 1 }], cell: "x" }],
    ];
    for (const head of [false, true]) {
      const id = String(
        await gate.hosted.mutation(seedKinds, { run: `declared-${head ? "head" : "merge"}` }),
      );
      await gate.idle();
      const author = new Author(gate, id, undefined, "kinds", "nested", kind);
      await author.catchUp();
      for (const [label, value] of steps) {
        const record = head
          ? author.record(
              "kinds:put",
              () => ({ id, field: "nested", value }),
              () => [],
              "a digest no row of it matches",
            )
          : author.put(value);
        const [answer] = await author.send([record]);
        await gate.idle();
        await author.catchUp();
        const held = (await gate.hosted.query(kindRow, { id })) as Record<string, Value> | null;
        const rendered = canonicalJson(held?.nested);
        const state = canonicalJson(author.fold.value(undefined));
        gate.check(
          rendered === state,
          `${head ? "head" : "merge"} ${label}: the row holds ${rendered}, the state ${state}`,
        );
        FieldLog.print(`  ${head ? "head" : "merge"} ${label}: ${answer?.outcome}, ${rendered}`);
      }
    }
  }

  async #gone(ref: string, label: string): Promise<void> {
    const { gate } = this;
    await gate.idle();
    for (let at = 0; at < 200; at += 1) {
      const held = (await gate.hosted.query(collected, { field: ref })) as boolean;
      if (held) {
        FieldLog.print(`  ${label}: control, the last document a step deletes, is gone`);
        return;
      }
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    gate.fail(`${label}: the field's documents stayed`);
  }

  async collect(): Promise<void> {
    const { gate } = this;
    const hosted = await gate.note();
    await hosted.send([hosted.whole("to go")]);
    await gate.idle();
    await gate.hosted.mutation(remove, { id: hosted.id });
    await this.#gone(hosted.ref, "a hosted delete");

    const replayed = await gate.note();
    await replayed.send([replayed.whole("to go")]);
    await gate.idle();
    await replayed.catchUp();
    await replayed.send([
      replayed.record(
        "notes:remove",
        () => ({ id: replayed.id }),
        () => [],
      ),
    ]);
    await this.#gone(replayed.ref, "a replayed delete");

    const outside = await gate.note();
    await outside.send([outside.whole("to go")]);
    await gate.idle();
    await outside.catchUp();
    await gate.hosted.mutation(outsideDelete, { id: outside.id });
    const late = await outside.send([outside.whole("to go, later")]);
    FieldLog.print(`  a write to a row deleted outside: ${late[0]?.outcome}`);
    await this.#gone(outside.ref, "a delete outside, with the next push's settle");

    const large = await gate.note();
    let text = "";
    for (let at = 0; at < 30; at += 1) {
      const records = [];
      for (let k = 0; k < 50; k += 1) {
        text += "t";
        records.push(large.whole(text));
      }
      await large.send(records);
    }
    await gate.idle();
    await gate.hosted.mutation(remove, { id: large.id });
    await this.#gone(large.ref, "1,500 log rows over more than one step");
  }

  async owed(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    await a.send([a.whole("to go")]);
    await gate.idle();
    await a.catchUp();
    const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
    const answers = await a.send([
      a.edits([{ path: [], change: { kind: "insert", rank: 0, text: "q" } }]),
    ]);
    const named = { field: a.ref, replica: a.replicaId, counter: a.counter };
    const asked = async (): Promise<{ owed: number; wedged: boolean }> => {
      const answer = record(
        await gate.hosted.query(pull, { request: { kind: "owed", rows: [named] } }),
      );
      return {
        owed: Array.isArray(answer?.owed) ? answer.owed.length : -1,
        wedged: answer?.wedged !== undefined,
      };
    };
    const before = await asked();
    await gate.hosted.mutation(outsideDelete, { id: a.id });
    await gate.hosted.mutation(release, {
      job,
      table: a.table,
      rowId: a.id,
      field: a.field,
      ref: a.ref,
    });
    await this.#gone(a.ref, "a plain delete before the show");
    const after = await asked();
    FieldLog.print(
      `  owed: pushed ${answers[0]?.outcome}; owed before ${before.owed}, after the pass ${after.owed}, wedged ${after.wedged}`,
    );
    gate.check(answers[0]?.outcome === "merge", `owed: the push answered ${answers[0]?.outcome}`);
    gate.check(before.owed === 1, "owed: the deferred row was not owed while held");
    gate.check(after.owed === 0, "owed: the collected row is still owed");
    gate.check(!after.wedged, "owed: the collected field answers wedged");
  }

  async overflow(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    const base = "x".repeat(990_000);
    const [seeded] = await a.send([a.whole(base)]);
    gate.check(seeded?.outcome === "merge", `the base answered ${seeded?.outcome}`);
    await gate.idle();
    await a.catchUp();
    const b = this.#second(a);
    await b.catchUp();
    const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
    const answers = (
      await Promise.all([
        a.send([a.whole(`${base}${"a".repeat(40_000)}`)]),
        b.send([b.whole(`${"b".repeat(40_000)}${base}`)]),
      ])
    ).flat();
    gate.check(
      answers.every(({ outcome }) => outcome === "merge"),
      `each fits alone: ${answers.map(({ outcome }) => outcome).join(",")}`,
    );
    const spent = await gate.spent(async () => {
      await gate.hosted.mutation(release, {
        job,
        table: a.table,
        rowId: a.id,
        field: a.field,
        ref: a.ref,
      });
    });
    FieldLog.table(spent);
    const held = (await gate.hosted.query(control, { field: a.ref })) as { failure?: unknown };
    gate.check(held.failure === undefined, `no wedge: ${String(held.failure)}`);
    await a.catchUp();
    await b.catchUp();
    const value = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    gate.check(value?.plain === a.text, "the row and the first writer agree");
    gate.check(value?.plain === b.text, "the row and the second writer agree");
    FieldLog.print(`  the row holds ${value?.plain?.length} scalars after the flip`);
  }

  /** {@link Carried}, {@link Settled} */
  async narrowed(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    await a.send([a.whole("x".repeat(BURIED))]);
    await gate.idle();
    await a.catchUp();
    const base = "y".repeat(990_000);
    await a.send([a.whole(base)]);
    await gate.idle();
    const b = this.#second(a);
    const c = this.#second(a);
    for (const device of [a, b, c]) await device.catchUp();
    const fresh = this.#second(a);
    const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
    const flag = b.record(
      "notes:flag",
      () => ({ run: "narrowed-flag" }),
      () => [],
    );
    FieldFinish.#bound(flag, b);
    const answers = (
      await Promise.all([
        a.send([a.whole(`${base}${"a".repeat(40_000)}`)]),
        c.send([c.whole(`${"c".repeat(40_000)}${base}`)]),
        b
          .send([flag])
          .then(async (held) => [
            ...held,
            ...(await b.send([b.whole(`${base}!`, "narrowed-run")])),
          ]),
      ])
    ).flat();
    gate.check(
      answers
        .map(({ outcome }) => outcome)
        .sort()
        .join(",") === "merge,merge,merge,none",
      `a growth answered ${answers.map(({ outcome }) => outcome).join(",")}`,
    );
    await fresh.grant();
    const record = fresh.record(
      "notes:set",
      () => ({ id: fresh.id, plain: "head narrowed" }),
      () => [],
      "a digest no row of it matches",
    );
    FieldFinish.#bound(record, fresh);
    const [answer] = await fresh.send([record]);
    gate.check(answer?.outcome === "head", `a Head below the floor answered ${answer?.outcome}`);
    const named = answer?.fields?.find(({ field }) => field === a.ref);
    const rows = (named?.carried ?? []).map((bytes) => Row.decode(new Uint8Array(bytes)));
    const at = rows.map(({ writer, counter }) => `${writer.hex}:${counter}`).join(",");
    const bare = (named?.spent ?? []).map(
      ({ writer, counter }) => `${new Writer(new Uint8Array(writer)).hex}:${counter}`,
    );
    gate.check(
      at === `${b.writer.hex}:2` && bare.join(",") === `${b.writer.hex}:1`,
      `a Head carried ${at} and bare ${bare.join(",")}, not b's rendering row and the refused row before it`,
    );
    await gate.hosted.mutation(release, {
      job,
      table: a.table,
      rowId: a.id,
      field: a.field,
      ref: a.ref,
    });
    await gate.idle();
    const held = (await gate.hosted.query(control, { field: a.ref })) as { failure?: unknown };
    gate.check(held.failure === undefined, `no wedge: ${String(held.failure)}`);
    for (const device of [a, b, c, fresh]) await device.catchUp();
    const value = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    for (const [label, device] of [
      ["first", a],
      ["second", b],
      ["third", c],
      ["Head's", fresh],
    ] as const)
      gate.check(value?.plain === device.text, `the row and the ${label} writer agree`);
    FieldLog.print(
      `  carried ${at} and ${bare.length} bare counters; the row holds ${value?.plain?.length} scalars`,
    );
  }

  /** {@link Unshown} A takeover, kicked settles and a reader feeding while the settle narrows. */
  async unshown(): Promise<void> {
    const { gate } = this;
    for (let round = 0; round < 3; round += 1) {
      const a = await gate.note();
      const b = this.#second(a);
      const c = this.#second(a);
      const reader = this.#second(a);
      const base = "x".repeat(990_000);
      await a.send([a.whole(base)]);
      await gate.idle();
      for (const held of [a, b, c, reader]) await held.catchUp();
      const named = { table: a.table, rowId: a.id, field: a.field, ref: a.ref };
      const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
      let reads = 0;
      const spent = await gate.spent(async () => {
        await Promise.all([
          a.send([a.whole(`${base}${"a".repeat(40_000)}`)]),
          b.send([b.whole(`${"b".repeat(40_000)}${base}`)]),
          c.send([c.whole(`${base}c`, "unshown-run")]),
        ]);
        await gate.hosted.mutation(release, { job, ...named });
        for (let held = 1; held > 0; held = await gate.busy()) {
          if (reads < KICKS) await gate.hosted.mutation(kick, named);
          await reader.catchUp();
          reads += 1;
        }
      });
      FieldLog.table(spent);
      for (const held of [a, b, c, reader]) await held.catchUp();
      const fresh = this.#second(a);
      await fresh.catchUp();
      const value = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
      for (const [who, held] of [
        ["a", a],
        ["b", b],
        ["c", c],
        ["reader", reader],
        ["a feed from null", fresh],
      ] as const)
        gate.check(value?.plain === held.text, `round ${round}: the row and ${who} agree`);
      gate.check(fresh.flipped.size > 0, `round ${round}: no row flipped, so nothing was tried`);
      FieldLog.print(
        `  round ${round}: ${reads} feeds while settling, ${fresh.flipped.size} flipped`,
      );
    }
  }

  async lifetime(): Promise<void> {
    const { gate } = this;
    const author = await gate.note();
    let previous: { first: Id; len: number } | undefined;
    let text = "";
    const replace = async (at: number): Promise<void> => {
      text = random(LIFETIME_TEXT);
      const first = new Id(author.writer, author.clock);
      const held = previous;
      const ops: Op[] =
        held === undefined
          ? []
          : [
              {
                path: [],
                form: {
                  kind: "delete",
                  first: held.first,
                  last: held.first.add(held.len - 1),
                },
              },
            ];
      ops.push({
        path: [],
        form: {
          kind: "insert",
          left: undefined,
          right: held?.first,
          side: held === undefined ? "right" : "left",
          first,
          text,
        },
      });
      const written = text;
      const record = author.record(
        "notes:set",
        () => ({ id: author.id, plain: written }),
        () => ops,
        written,
      );
      FieldFinish.#named(record, author);
      const { answers } = (await gate.hosted.mutation(
        makeFunctionReference<"mutation">("embedded:push"),
        author.batch([record]),
      )) as { answers: { outcome: string; readyThrough: number; error?: unknown }[] };
      const [answer] = answers;
      author.acked = Math.max(author.acked, answer?.readyThrough ?? -1);
      if (answer?.outcome === "merge") previous = { first, len: LIFETIME_TEXT };
      else gate.fail(`a replace at ${at} answered ${JSON.stringify(answer)}`);
    };
    let done = 0;
    const measured = async (count: number): Promise<void> => {
      for (; done < count; done += 1) {
        await replace(done);
        await gate.idle();
      }
      const spent = await gate.spent(async () => {
        await replace(done);
      });
      done += 1;
      FieldLog.print(`  a replace at ${(done * LIFETIME_TEXT) / 1_000_000} MB of lifetime scalars`);
      FieldLog.table(spent);
    };
    await measured(40);
    await measured(400);
    await gate.idle();
    const held = (await gate.hosted.query(row, { id: author.id })) as { plain?: string } | null;
    gate.check(held?.plain === text, "the row holds the last replace past 2 MiB");
  }

  async pinned(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    const b = this.#second(a);
    await b.catchUp();
    await b.send([b.whole("b writes once, and is never seen again")]);
    await gate.idle();
    await a.catchUp();
    let refusedAt: number | undefined;
    for (let at = 0; at < 60 && refusedAt === undefined; at += 1) {
      const [answer] = await a.send([a.whole(random(LIFETIME_TEXT))]);
      if (answer?.outcome !== "merge") refusedAt = at;
      await gate.idle();
      await a.catchUp();
    }
    FieldLog.print(
      refusedAt === undefined
        ? "  never refused in 3.8 MB"
        : `  refused at ${(refusedAt * LIFETIME_TEXT) / 1_000_000} MB of deleted scalars the floor cannot pass`,
    );
  }

  static #root(ref: string): Root {
    const bin = process.env.FIELDLOG_CONVEX;
    const project = process.env.FIELDLOG_PROJECT;
    if (bin === undefined || project === undefined)
      throw new Error("FIELDLOG_CONVEX and FIELDLOG_PROJECT name the CLI and its project");
    const lines = execFileSync(
      bin,
      ["data", "fieldRoots", "--component", "embedded", "--limit", "50", "--format", "jsonLines"],
      { cwd: project, env: process.env, encoding: "utf8", maxBuffer: 1 << 28 },
    );
    for (const line of lines.split("\n")) {
      if (line.trim() === "") continue;
      const held = JSON.parse(
        line
          .replace(/Bytes\("([^"]*)"\)/g, '"$1"')
          .replace(/(?<=[:[,] )(-?\d+)n(?=\s*[,}\]])/g, "$1"),
      ) as {
        field: string;
        purging?: unknown;
        remainder?: number;
        pinned?: unknown;
        pinners?: string[];
        floor?: unknown;
        containers: { entries: { n: number; live?: number; vis: number }[] }[];
      };
      if (held.field !== ref) continue;
      let deleted = 0;
      for (const { entries } of held.containers)
        for (const { n, live, vis } of entries) deleted += (live ?? n) - vis;
      return {
        purging: held.purging !== undefined,
        remainder: held.remainder ?? 0,
        deleted,
        pinned: held.pinned !== undefined,
        pinners: held.pinners?.length ?? 0,
        floor: JSON.stringify(held.floor),
      };
    }
    throw new Error(`no root for ${ref}`);
  }

  async #step(author: Author): Promise<boolean> {
    const answer = (await this.gate.hosted.mutation(step, {
      table: "notes",
      rowId: author.id,
      field: "plain",
      ref: author.ref,
    })) as { more: boolean };
    return answer.more;
  }

  async #steps(author: Author, trace: Root[], stop?: (root: Root) => boolean): Promise<void> {
    for (let steps = 0; steps < PASS_STEPS; steps += 1) {
      const more = await this.#step(author);
      const root = FieldFinish.#root(author.ref);
      trace.push(root);
      FieldLog.print(`  step ${trace.length}: more ${more}, ${JSON.stringify(root)}`);
      if (!more || stop?.(root) === true) return;
    }
    this.gate.fail(`a settle still had more after ${PASS_STEPS} steps`);
  }

  async #sent(author: Author, text: string): Promise<void> {
    await this.gate.hosted.mutation(hold, { field: author.ref });
    await author.send([author.whole(text)]);
    await this.gate.idle();
  }

  static #ends(trace: readonly Root[], from: Root): Root[] {
    const ends: Root[] = [];
    let before = from;
    for (const root of trace) {
      const buried =
        root.purging ||
        before.purging ||
        root.remainder !== before.remainder ||
        root.pinned !== before.pinned ||
        root.floor !== before.floor;
      if (buried && !root.purging) ends.push(root);
      before = root;
    }
    return ends;
  }

  async #pinned(a: Author, b: Author, trace: Root[], rewrites: number): Promise<void> {
    await b.catchUp();
    await this.#sent(b, "b writes once, and is never seen again");
    await this.#steps(b, []);
    for (let at = 0; at < rewrites; at += 1) {
      await a.catchUp();
      await this.#sent(a, random(RELEASE_TEXT));
      await this.#steps(a, trace);
    }
  }

  async released(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    const b = this.#second(a);
    const trace: Root[] = [];
    await this.#pinned(a, b, trace, 3);
    await a.catchUp();
    await this.#sent(a, random(RELEASE_TEXT));
    await this.#steps(a, trace, (root) => root.purging);
    gate.check(trace.at(-1)?.purging === true, "the fourth rewrite's pass took one step");
    const inside = trace.length - 1;
    await b.catchUp();
    await this.#sent(b, `${b.text}!`);
    await this.#steps(a, trace);
    const before = trace[inside];
    if (before === undefined) throw new Error("no step recorded");
    const [lagged, freed, ...more] = FieldFinish.#ends(trace.slice(inside + 1), before);
    FieldLog.print(
      `  b caught up inside the pass: ${trace.length - 1 - inside} steps; its end left ${lagged?.remainder} deleted not dead, pinners ${lagged?.pinners}; the next pass left deleted ${freed?.deleted}, remainder ${freed?.remainder}, pinned ${freed?.pinned}; ${more.length} further pass ends`,
    );
    gate.check(
      lagged !== undefined &&
        lagged.pinned &&
        lagged.pinners === 0 &&
        lagged.remainder > 64 * 16_384,
      `the pass over more than 64 pages ended with pinners ${lagged?.pinners}, though every writer covers its deletions`,
    );
    gate.check(
      freed !== undefined && freed.deleted === 0 && freed.remainder === 0 && !freed.pinned,
      `the settle after the pin's release left ${freed?.deleted} deleted scalars not dead`,
    );
    gate.check(more.length === 0, `${more.length} passes ended after the release`);
    await this.#quiet(a, "the release");
  }

  async typing(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    const trace: Root[] = [];
    await this.#sent(a, random(RELEASE_TEXT));
    await this.#steps(a, []);
    await a.catchUp();
    await gate.hosted.mutation(hold, { field: a.ref });
    for (let at = 0; at < 3; at += 1) await a.send([a.whole(random(RELEASE_TEXT))]);
    await gate.idle();
    await this.#steps(a, trace, (root) => root.purging);
    gate.check(trace.at(-1)?.purging === true, "three rewrites' pass took one step");
    const inside = trace.length - 1;
    await a.catchUp();
    await this.#sent(a, random(RELEASE_TEXT));
    await this.#steps(a, trace);
    const before = trace[inside];
    if (before === undefined) throw new Error("no step recorded");
    const [typed, freed, ...more] = FieldFinish.#ends(trace.slice(inside + 1), before);
    FieldLog.print(
      `  a typed inside the pass: ${trace.length - 1 - inside} steps; its end left ${typed?.remainder} deleted not dead, pinners ${typed?.pinners}; the next pass left deleted ${freed?.deleted}, remainder ${freed?.remainder}, pinned ${freed?.pinned}; ${more.length} further pass ends`,
    );
    gate.check(
      typed !== undefined && typed.pinned && typed.pinners === 0 && typed.remainder >= 16_384,
      `the pass a typed inside ended with remainder ${typed?.remainder}, pinners ${typed?.pinners}`,
    );
    gate.check(
      freed !== undefined && freed.deleted === 0 && freed.remainder === 0 && !freed.pinned,
      `the release after a lone writer's pass left ${freed?.deleted} deleted scalars not dead`,
    );
    gate.check(more.length === 0, `${more.length} passes ended after the release`);
    await this.#quiet(a, "the release");
  }

  async #quiet(author: Author, after: string): Promise<void> {
    const settled = FieldFinish.#root(author.ref);
    for (let again = 0; again < 3; again += 1)
      this.gate.check(!(await this.#step(author)), `a settle after ${after} had more`);
    this.gate.check(
      JSON.stringify(FieldFinish.#root(author.ref)) === JSON.stringify(settled),
      `a settle after ${after} changed the root`,
    );
  }

  async silent(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    const b = this.#second(a);
    const trace: Root[] = [];
    const start: Root = {
      purging: false,
      remainder: 0,
      deleted: 0,
      pinned: false,
      pinners: 0,
      floor: "undefined",
    };
    await this.#pinned(a, b, trace, 4);
    const ends = FieldFinish.#ends(trace, start);
    const last = trace.at(-1);
    FieldLog.print(
      `  b never writes again: ${trace.length} steps over 4 rewrites, ${ends.length} pass ends; the root ends at deleted ${last?.deleted}, remainder ${last?.remainder}, pinners ${last?.pinners}`,
    );
    gate.check(
      last?.pinned === true && last.pinners === 1 && last.remainder > 0,
      "b's pin did not stay",
    );
    await this.#quiet(a, "a silent pinner's pass");
  }

  async #one(label: string, work: () => Promise<void>): Promise<void> {
    const spent = await this.gate.spent(work);
    FieldLog.print(`  ${label}`);
    FieldLog.table(spent);
  }

  async costs(): Promise<void> {
    const { gate } = this;
    for (const [label, size] of [
      ["n", 10_000],
      ["10n", 100_000],
    ] as const) {
      const author = await gate.note();
      await author.send([author.whole(random(size))]);
      await gate.idle();
      await author.catchUp();
      const text = author.text;
      await this.#one(`Head compile, ${label}: a row of ${size} scalars, one changed`, async () => {
        await author.send([
          author.record(
            "notes:set",
            () => ({ id: author.id, plain: `${text}!` }),
            () => [],
            "a digest no row of it matches",
          ),
        ]);
      });
    }
    for (const [label, size] of [
      ["n", 50],
      ["10n", 500],
    ] as const) {
      const field = schema.analysis.storeSchema.tables
        .find(({ name }) => name === "kinds")
        ?.mergeFields?.find(({ field: named }) => named === "nested");
      if (field === undefined) throw new Error("no nested field");
      const id = String(await gate.hosted.mutation(seedKinds, { run: `list-${label}` }));
      await gate.idle();
      const author = new Author(gate, id, undefined, "kinds", "nested", Kinds.of(field));
      await author.catchUp();
      const items: Value[] = [];
      const { id: note } = await gate.note();
      for (let at = 0; at < size; at += 25) {
        const records = [];
        for (let k = 0; k < 25; k += 1) {
          items.push(note);
          records.push(author.put({ ids: [...items] }));
        }
        await author.send(records);
      }
      await gate.idle();
      await author.catchUp();
      items.push(note);
      await this.#one(`a list's fold, ${label}: ${size} rows of history`, async () => {
        await author.send([author.put({ ids: [...items] })]);
      });
    }
    for (const [label, size] of [
      ["n", 100],
      ["10n", 1000],
    ] as const) {
      const author = await gate.note();
      let text = "";
      for (let at = 0; at < size; at += 50) {
        const records = [];
        for (let k = 0; k < 50; k += 1) {
          text += "t";
          records.push(author.whole(text));
        }
        await author.send(records);
      }
      await gate.idle();
      const before = author.acked;
      await this.#one(`a retire, ${label}: ${size} receipts acknowledged at once`, async () => {
        text += "t";
        author.acked = before;
        await author.send([author.whole(text)]);
      });
      text += "t";
      const record = author.whole(text);
      await author.send([record]);
      await this.#one(`a resend, ${label}: answered by its receipt`, async () => {
        const replayed = await gate.hosted.mutation(
          makeFunctionReference<"mutation">("embedded:push"),
          author.batch([record], -1),
        );
        const answer = (replayed as { answers: { outcome: string }[] }).answers[0];
        gate.check(answer?.outcome === "merge", `a resend answered ${answer?.outcome}`);
      });
    }
    for (const [label, size] of [
      ["n", 10_000],
      ["10n", 100_000],
    ] as const) {
      const author = await gate.note();
      await author.send([author.whole(random(size))]);
      await gate.idle();
      await author.catchUp();
      const { spent, bytes } = await gate.rerun(author.run, async () => {
        await author.send([author.whole(`${author.text}!`)]);
        await gate.idle();
      });
      FieldLog.print(`  a settle's row resent, ${label}: ${size} scalars, ${bytes} bytes answered`);
      FieldLog.table(spent);
    }
  }

  async hosted(): Promise<void> {
    for (const label of ["first", "second"])
      await this.#one(`a hosted insert of a collaborative row, ${label}`, async () => {
        await this.gate.hosted.mutation(create, {});
      });
  }
}
