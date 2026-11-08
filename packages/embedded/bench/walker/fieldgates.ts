import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { randomBytes } from "node:crypto";

import { canonicalJson } from "../../src/lib/hash";
import { Minted } from "../../src/lib/minted";
import { Frontier as Seen, Row } from "../../src/sequence/fold/row";
import { Kinds } from "../../src/server/kinds";
import schema from "../linear/convex/schema";
import { Handed } from "../../src/component/sequenced/handed";
import { Tail as Tailing, type Tailed } from "../../src/component/sequenced/tail";
import { type Cut, Cuts } from "../../src/component/sequenced/cut";
import { View } from "../../src/component/sequenced/view";
import { Writer } from "../../src/sequence/id";
import { Author, FieldLog, type Spent } from "./fieldlog";
import { TailCost } from "./tailcost";
import type {
  Absorbed,
  Adopted,
  Highest,
  Listed,
  Root,
  Settled,
  Snapshot,
  Tail,
  Unplaced,
} from "../../../../docs/spec/fields/log.yaml";
import type { Unwritten } from "../../../../docs/spec/fields/kinds.yaml";
import type { Shared } from "../../../../docs/spec/fields/lineage.yaml";
import type { Frontier } from "../../../../docs/spec/fields/merge.yaml";

const row = makeFunctionReference<"query">("fieldlog:row");
const kindRow = makeFunctionReference<"query">("fieldlog:kind");
const control = makeFunctionReference<"query">("fieldlog:control");
const hold = makeFunctionReference<"mutation">("fieldlog:hold");
const release = makeFunctionReference<"mutation">("fieldlog:release");
const seedKinds = makeFunctionReference<"mutation">("kinds:seed");
const outside = makeFunctionReference<"mutation">("fieldlog:outside");
const viewed = makeFunctionReference<
  "query",
  { field: string; kind: unknown; after: ArrayBuffer; tail?: Tailed },
  { cuts: Cut[]; tail: Tailed; below: boolean }
>("fieldlog:view");
const paired = makeFunctionReference<"query", { id: string }, { pair?: Value } | null>(
  "fieldlog:kind",
);

const CELL = 400_000;
const BACKLOG = 256;

const print = (line: string): void => {
  process.stdout.write(`${line}\n`);
};

/** The field log's gates of lane dcomp3, beside `FieldReview`'s. */
export class FieldGates {
  constructor(private readonly gate: FieldLog) {}

  static sections(gate: FieldLog): readonly (readonly [string, () => Promise<void>])[] {
    const gates = new FieldGates(gate);
    return [
      ["unplaced: two writers, a record built on its own Head", () => gates.unplaced()],
      [
        "listed: one settle folds two pushes of one writer, then a third writer",
        () => gates.listed(),
      ],
      ["deferred: a writer whose only row lies past a slice", () => gates.deferred()],
      ["fabricated: a record naming a row no replay inserted", () => gates.fabricated()],
      ["closure: one writer's 32 and 256 records of one field in one push", () => gates.closure()],
      [
        "tailrows: one writer's 30 and 300 records of a one-letter field in one push",
        () => gates.tailrows(),
      ],
      ["adopted: an outside edit, then two rendering inserts in one push", () => gates.adopted()],
      ["forged: a merge whose frontier names none of its writer's rows", () => gates.forged()],
      [
        "headed: 16 and 64 records at head in one push, past as many unsettled",
        () => gates.headed(),
      ],
      [
        "pushread: 8 and 80 records at head in one push, each deleting a settled scalar",
        () => gates.pushread(),
      ],
      ["honest: three records of one writer, the middle rejected", () => gates.honest()],
      ["lists: 8 and 32 list records in one push past as many stored", () => gates.lists()],
      ["carry: 8 and 32 list records in one push past 256 stored", () => gates.carry()],
      ["ceiling: 400 KB cells past a held backlog until a push refuses", () => gates.ceiling()],
      ["raised: a record writes a field unnamed between two that name it", () => gates.raised()],
      ["tailcost: codec calls and map writes a record spends at 8 and 32", () => gates.cost()],
      [
        "reach: a key no known row wrote, past a range another key's rows absorbed",
        () => gates.reach(),
      ],
    ];
  }

  async #nested(label: string): Promise<{ id: string; make: () => Promise<Author> }> {
    const { gate } = this;
    const field = schema.analysis.storeSchema.tables
      .find(({ name }) => name === "kinds")
      ?.mergeFields?.find(({ field: named }) => named === "nested");
    if (field === undefined) throw new Error("no nested field");
    const id = String(await gate.hosted.mutation(seedKinds, { run: `${label}-${Date.now()}` }));
    await gate.idle();
    return {
      id,
      make: async () => {
        const author = new Author(gate, id, undefined, "kinds", "nested", Kinds.of(field));
        await author.catchUp();
        return author;
      },
    };
  }

  static #ops(this: void, record: Record<string, unknown>): string {
    const fields: unknown = record.fields;
    const bytes: unknown = Array.isArray(fields) ? Reflect.get(fields[0], "row") : undefined;
    if (!(bytes instanceof ArrayBuffer)) return "";
    return Row.decode(new Uint8Array(bytes))
      .ops.map(({ path, form }) => `${form.kind}@${canonicalJson(path)}`)
      .join(",");
  }

  static #grown(author: Author, n: number, cell?: string): Value {
    const held = author.fold.value(undefined) as { list?: Value[]; cell?: Value } | undefined;
    return {
      ...held,
      list: [...(held?.list ?? []), { n, v: n }],
      ...(cell === undefined ? {} : { cell }),
    };
  }

  async #same(id: string, authors: readonly Author[], label: string): Promise<void> {
    const { gate } = this;
    await gate.idle();
    for (const author of authors) await author.catchUp();
    const held = (await gate.hosted.query(kindRow, { id })) as Record<string, Value> | null;
    const rendered = canonicalJson(held?.nested);
    const failure = (await gate.hosted.query(control, { field: authors[0]?.ref ?? "" })) as {
      failure?: string;
    } | null;
    print(
      `  ${label}: the row holds ${rendered.slice(0, 120)}; control ${failure?.failure ?? "unwedged"}`,
    );
    gate.check(failure?.failure === undefined, `${label}: the field wedged: ${failure?.failure}`);
    for (const [at, author] of authors.entries()) {
      const state = canonicalJson(author.fold.value(undefined));
      gate.check(
        rendered === state,
        `${label}: the row and writer ${at} differ: ${state.slice(0, 120)}`,
      );
    }
  }

  /** {@link Listed}: one settle folds pushes at seq 1, 2 and 1; the next fold reads log order. */
  async listed(): Promise<void> {
    const { gate } = this;
    const { id, make } = await this.#nested("listed");
    const a = await make();
    await a.send([a.put(FieldGates.#grown(a, 0))]);
    await gate.idle();
    await a.catchUp();
    const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
    const first = a.put(FieldGates.#grown(a, 1));
    const second = a.put(FieldGates.#grown(a, 2));
    const answers = [
      ...(await a.send([first, second])),
      ...(await a.send([a.put(FieldGates.#grown(a, 3))])),
    ];
    await gate.hosted.mutation(release, {
      job,
      table: "kinds",
      rowId: id,
      field: "nested",
      ref: a.ref,
    });
    await gate.idle();
    const c = await make();
    answers.push(...(await c.send([c.put(FieldGates.#grown(c, 4))])));
    print(`  answers ${answers.map(({ outcome }) => outcome).join(", ")}`);
    gate.check(
      answers.every(({ outcome }) => outcome === "merge"),
      `listed: answered ${answers.map(({ outcome }) => outcome).join(", ")}`,
    );
    await this.#same(id, [a, c], "listed");
  }

  /** {@link Listed}, {@link Settled}: c's deferred row past a slice is named before a seed moves. */
  async deferred(): Promise<void> {
    const { gate } = this;
    const { id, make } = await this.#nested("deferred");
    const a = await make();
    await a.send([a.put(FieldGates.#grown(a, 0))]);
    await gate.idle();
    const c = await make();
    const b = await make();
    await b.send([b.put(FieldGates.#grown(b, 1))]);
    await gate.idle();
    await a.catchUp();
    await a.send([a.put(FieldGates.#grown(a, 2))]);
    await gate.idle();
    await a.catchUp();
    const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
    const large = [];
    for (let at = 0; at < 6; at += 1)
      large.push(a.put(FieldGates.#grown(a, 10 + at, String.fromCharCode(0x41 + at).repeat(CELL))));
    const answers = await a.send(large);
    answers.push(...(await c.send([c.put(FieldGates.#grown(c, 20))])));
    await gate.hosted.mutation(release, {
      job,
      table: "kinds",
      rowId: id,
      field: "nested",
      ref: a.ref,
    });
    print(`  answers ${answers.map(({ outcome }) => outcome).join(", ")}`);
    gate.check(
      answers.every(({ outcome }) => outcome === "merge"),
      `deferred: answered ${answers.map(({ outcome }) => outcome).join(", ")}`,
    );
    await this.#same(id, [a, b, c], "deferred");
    const held = (await gate.hosted.query(kindRow, { id })) as {
      nested?: { list?: { n: number }[] };
    } | null;
    gate.check(
      held?.nested?.list?.some(({ n }) => n === 20) === true,
      "deferred: c's item is not in the row",
    );
  }

  /**
   * {@link Unplaced}: a's record built on its own record that went Head deletes its last scalar
   * while another writer's text stands shown and unnamed by a's frontier: the Head deletes a's
   * scalar, never the other writer's.
   */
  async unplaced(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    await a.send([a.whole("-+")]);
    await gate.idle();
    await a.catchUp();
    const other = new Author(gate, a.id, a.cap);
    await other.catchUp();
    await other.send([other.edits([{ path: [], change: { kind: "insert", rank: 0, text: "Q" } }])]);
    const headed = a.record(
      "notes:set",
      (written) => ({ id: a.id, plain: written }),
      (frontier, counter, clock) =>
        a.fold.author(
          frontier,
          [a.writer, counter],
          [a.writer, clock],
          [{ path: [], change: { kind: "insert", rank: 2, text: "ab" } }],
        ),
      "a digest no run renders",
    );
    const built = a.edits([{ path: [], change: { kind: "delete", rank: 3, len: 1 } }]);
    const answers = await a.send([headed, built]);
    await gate.idle();
    const held = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    print(
      `  answers ${answers.map(({ outcome }) => outcome).join(", ")}; the row holds ${JSON.stringify(held?.plain)}`,
    );
    gate.check(
      held?.plain === "Q-+a",
      `unplaced: the row holds ${JSON.stringify(held?.plain)}, not "Q-+a": the Head deleted another scalar than the run did`,
    );
  }

  /** {@link Shared} */
  async fabricated(): Promise<void> {
    const { gate } = this;
    const { id, make } = await this.#nested("fabricated");
    const a = await make();
    const missing = Minted.text("notes", randomBytes(16));
    const answers = await a.send([a.put({ ids: [missing] })]);
    print(`  answers ${answers.map(({ outcome }) => outcome).join(", ")}`);
    gate.check(
      answers.every(({ outcome }) => outcome === "merge"),
      `fabricated: answered ${answers.map(({ outcome }) => outcome).join(", ")}`,
    );
    await gate.idle();
    const held = (await gate.hosted.query(kindRow, { id })) as Record<string, Value> | null;
    print(`  the row holds ${canonicalJson(held?.nested)}`);
  }

  /** {@link Adopted}, {@link Snapshot} */
  async adopted(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    await a.send([a.whole("abcdefgh", a.run)]);
    await gate.idle();
    await a.catchUp();
    await gate.hosted.mutation(outside, { id: a.id, plain: "XYabcdefgh" });
    const answers = await a.send([
      a.edits([{ path: [], change: { kind: "insert", rank: 8, text: "Z" } }], a.run),
      a.edits([{ path: [], change: { kind: "insert", rank: 9, text: "W" } }], a.run),
    ]);
    await gate.idle();
    await a.catchUp();
    const held = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    const failure = (await gate.hosted.query(control, { field: a.ref })) as {
      failure?: string;
    } | null;
    print(
      `  answers ${answers.map(({ outcome }) => outcome).join(", ")}; the row holds ${JSON.stringify(held?.plain)}, the log ${JSON.stringify(a.text)}`,
    );
    gate.check(
      answers.every(({ outcome }) => outcome === "merge"),
      `adopted: answered ${answers.map(({ outcome }) => outcome).join(", ")}`,
    );
    gate.check(
      held?.plain === "XYabcdefghZW" && a.text === held.plain,
      `adopted: the row holds ${JSON.stringify(held?.plain)} and the log ${JSON.stringify(a.text)}, not "XYabcdefghZW"`,
    );
    gate.check(failure?.failure === undefined, `adopted: the field wedged: ${failure?.failure}`);
  }

  /** {@link Root} */
  async forged(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    const x = new Author(gate, a.id, a.cap);
    await x.catchUp();
    await x.send([x.whole("xy")]);
    await gate.idle();
    await a.catchUp();
    await a.send([a.whole("xy", a.run)]);
    await gate.idle();
    await a.catchUp();
    const record = a.record(
      "notes:setRun",
      () => ({ id: a.id, plain: "Q", run: a.run }),
      (frontier, counter, clock) =>
        a.fold.author(
          frontier,
          [a.writer, counter],
          [a.writer, clock],
          [{ path: [], change: { kind: "insert", rank: 0, text: "Q" } }],
        ),
      "Q",
      new Seen(),
    );
    const [answer] = await a.send([record]);
    const named = answer?.fields?.find(({ field }) => field === a.ref);
    const pushed = (record.fields as { row: ArrayBuffer }[])[0]?.row;
    const bytes = named?.row ?? pushed;
    const committed = bytes === undefined ? undefined : Row.decode(new Uint8Array(bytes));
    const names = committed?.frontier.get(a.writer) ?? 0;
    const knows = committed?.frontier.get(x.writer) ?? 0;
    await gate.idle();
    await a.catchUp();
    await x.catchUp();
    const held = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    const failure = (await gate.hosted.query(control, { field: a.ref })) as {
      failure?: string;
    } | null;
    print(
      `  answered ${answer?.outcome}; the row the log keeps names its writer's ${names} of 1 and the other's ${knows} of ${x.counter}; the row holds ${JSON.stringify(held?.plain)}`,
    );
    gate.check(
      names === 1 && knows === x.counter,
      `forged: the kept row names its writer's ${names} and the other's ${knows}, not 1 and ${x.counter}`,
    );
    gate.check(failure?.failure === undefined, `forged: the field wedged: ${failure?.failure}`);
    gate.check(
      held?.plain === a.text && held.plain === x.text,
      `forged: the row holds ${JSON.stringify(held?.plain)}, the writers ${JSON.stringify(a.text)} and ${JSON.stringify(x.text)}`,
    );
  }

  /** {@link Tail} */
  /**
   * {@link Highest}: the documents a record at head reads at 10N records of one push, each record
   * deleting the first scalar a settled text still shows, so every earlier row names a settled id.
   */
  async pushread(): Promise<void> {
    const { gate } = this;
    const each = new Map<number, number>();
    for (const count of [8, 80]) {
      const a = await gate.note();
      let text = "abcdefghijklmnopqrstuvwxyz".repeat(4);
      await a.send([a.whole(text)]);
      await gate.idle();
      const records = Array.from({ length: count }, () => {
        text = text.slice(1);
        return { ...a.whole(text), fields: [] };
      });
      const answers: { outcome: string }[] = [];
      const spent = await gate.spent(async () => {
        answers.push(...(await a.send(records)));
      });
      const pushed = spent.get("embedded:push");
      const held = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
      each.set(count, (pushed?.documents ?? 0) / count);
      print(
        `  ${count} records: ${pushed?.runs ?? 0} pushes, ${pushed?.documents ?? 0} documents, ${((pushed?.documents ?? 0) / count).toFixed(1)} a record`,
      );
      gate.check(
        answers.every(({ outcome }) => outcome === "head"),
        `pushread: ${count} answered ${[...new Set(answers.map(({ outcome }) => outcome))].join(", ")}`,
      );
      gate.check(held?.plain === text, `pushread: the row holds ${JSON.stringify(held?.plain)}`);
    }
    const ratio = (each.get(80) ?? 0) / (each.get(8) ?? 1);
    print(`  documents a record at 80 over 8: ${ratio.toFixed(2)}x`);
    gate.check(ratio <= 1.5, `pushread: documents a record at 80 are ${ratio.toFixed(2)}x 8's`);
  }

  async headed(): Promise<void> {
    const { gate } = this;
    const each = new Map<number, number>();
    for (const count of [16, 64]) {
      const a = await gate.note();
      const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
      let text = "";
      const unnamed = (): Record<string, unknown> => {
        text += "h";
        return { ...a.whole(text), fields: [] };
      };
      const answers = await a.send(Array.from({ length: count }, unnamed));
      const records = Array.from({ length: count }, unnamed);
      const spent = await gate.spent(async () => {
        answers.push(...(await a.send(records)));
      });
      await gate.hosted.mutation(release, {
        job,
        table: "notes",
        rowId: a.id,
        field: "plain",
        ref: a.ref,
      });
      await gate.idle();
      const pushed = spent.get("embedded:push");
      const held = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
      each.set(count, (pushed?.documents ?? 0) / count);
      print(
        `  ${count} records past ${count} unsettled: ${pushed?.runs ?? 0} pushes, ${pushed?.documents ?? 0} documents, ${((pushed?.documents ?? 0) / count).toFixed(1)} a record; answers ${[...new Set(answers.map(({ outcome }) => outcome))].join(", ")}`,
      );
      gate.check(
        answers.every(({ outcome }) => outcome === "head"),
        `headed: ${count} answered ${answers.map(({ outcome }) => outcome).join(", ")}`,
      );
      gate.check(held?.plain === text, `headed: the row holds ${held?.plain?.length} scalars`);
    }
    const ratio = (each.get(64) ?? 0) / (each.get(16) ?? 1);
    print(`  documents a record at 64 over 16: ${ratio.toFixed(2)}x`);
    gate.check(ratio <= 1.5, `headed: documents a record at 64 are ${ratio.toFixed(2)}x 16's`);
  }

  /** {@link Tail} */
  async lists(): Promise<void> {
    const { gate } = this;
    const each = new Map<number, number>();
    for (const count of [8, 32]) {
      const { id, make } = await this.#nested(`lists-${count}`);
      const a = await make();
      const c = await make();
      const grown = () => a.put(FieldGates.#grown(a, a.counter));
      await a.send(Array.from({ length: count }, grown));
      await gate.idle();
      const spent = await gate.spent(async () => {
        const answers = await a.send(Array.from({ length: count }, grown));
        gate.check(
          answers.every(({ outcome }) => outcome === "merge"),
          `lists: ${count} answered ${answers.map(({ outcome }) => outcome).join(", ")}`,
        );
      });
      const pushed = spent.get("embedded:push");
      each.set(count, (pushed?.documents ?? 0) / count);
      print(
        `  ${count} records past ${count} stored: ${pushed?.runs ?? 0} pushes, ${pushed?.documents ?? 0} documents, ${((pushed?.documents ?? 0) / count).toFixed(1)} a record`,
      );
      await this.#same(id, [a, c], `lists ${count}`);
    }
    const ratio = (each.get(32) ?? 0) / (each.get(8) ?? 1);
    print(`  documents a record at 32 over 8: ${ratio.toFixed(2)}x`);
    gate.check(ratio <= 1.5, `lists: documents a record at 32 are ${ratio.toFixed(2)}x 8's`);
  }

  static #crossed(label: string, count: number, pushed: Spent | undefined): number {
    const runs = pushed?.runs ?? 0;
    const each = ((pushed?.arguments ?? 0) + (pushed?.results ?? 0)) / count;
    print(
      `  ${label}: ${runs} pushes; a record ${((pushed?.documents ?? 0) / count).toFixed(1)} documents, ${((pushed?.bytes ?? 0) / count / 1024).toFixed(1)} KB read, ${((pushed?.arguments ?? 0) / count / 1024).toFixed(1)} KB of nested arguments and ${((pushed?.results ?? 0) / count / 1024).toFixed(1)} KB of results; a push ${((pushed?.bytes ?? 0) / Math.max(1, runs) / 1024).toFixed(0)} KB read; the longest crossing ${((pushed?.largest ?? 0) / 1024).toFixed(1)} KB`,
    );
    return each;
  }

  /** {@link Tail}: what a list record carries through its push's nested calls past a deep backlog. */
  async carry(): Promise<void> {
    const { gate } = this;
    const each = new Map<number, number>();
    for (const count of [8, 32]) {
      const { id, make } = await this.#nested(`carry-${count}`);
      const a = await make();
      const c = await make();
      const grown = () => a.put(FieldGates.#grown(a, a.counter));
      for (let at = 0; at < BACKLOG; at += 64) await a.send(Array.from({ length: 64 }, grown));
      await gate.idle();
      const spent = await gate.spent(async () => {
        const answers = await a.send(Array.from({ length: count }, grown));
        gate.check(
          answers.every(({ outcome }) => outcome === "merge"),
          `carry: ${count} answered ${answers.map(({ outcome }) => outcome).join(", ")}`,
        );
      });
      each.set(
        count,
        FieldGates.#crossed(
          `${count} records past ${BACKLOG} stored`,
          count,
          spent.get("embedded:push"),
        ),
      );
      await this.#same(id, [a, c], `carry ${count}`);
    }
    const ratio = (each.get(32) ?? 0) / (each.get(8) ?? 1);
    print(`  nested bytes a record at 32 over 8: ${ratio.toFixed(2)}x`);
    gate.check(ratio <= 1.5, `carry: nested bytes a record at 32 are ${ratio.toFixed(2)}x 8's`);
  }

  /** {@link Tail}: unsettled 400 KB cells pile up until a push refuses typed, never untyped. */
  async ceiling(): Promise<void> {
    const { gate } = this;
    const { id, make } = await this.#nested("ceiling");
    const a = await make();
    await a.send([a.put(FieldGates.#grown(a, 0))]);
    await gate.idle();
    await a.catchUp();
    const job: unknown = await gate.hosted.mutation(hold, { field: a.ref });
    let held = 0;
    for (let push = 0; push < 12; push += 1) {
      const records = Array.from({ length: 4 }, (_, at) =>
        a.put(FieldGates.#grown(a, a.counter, String.fromCharCode(0x41 + at).repeat(CELL))),
      );
      let answered = "";
      const spent = await gate.spent(async () => {
        try {
          const answers = await a.send(records);
          answered = answers
            .map(({ outcome, error }) =>
              error === undefined
                ? outcome
                : `${outcome} ${error.code}/${error.refusal} (${error.reason})`,
            )
            .join(", ");
        } catch (error) {
          answered = `threw ${error instanceof Error ? error.message.slice(0, 200) : String(error)}`;
        }
      });
      const pushed = spent.get("embedded:push");
      print(
        `  ${held} cells held (${((held * CELL) / 1048576).toFixed(1)} MiB): ${answered}; the longest crossing ${((pushed?.largest ?? 0) / 1048576).toFixed(2)} MiB, ${pushed?.threw ?? 0} nested calls threw, ${((pushed?.bytes ?? 0) / 1048576).toFixed(2)} MiB read`,
      );
      gate.check(
        !answered.startsWith("threw") && !answered.includes("EMBEDDED_REJECTED"),
        `ceiling: past ${held} cells a push answered ${answered}`,
      );
      held += answered.split(", ").filter((outcome) => outcome === "merge").length;
      if (!answered.split(", ").every((outcome) => outcome === "merge")) break;
    }
    await gate.hosted.mutation(release, {
      job,
      table: "kinds",
      rowId: id,
      field: "nested",
      ref: a.ref,
    });
    await gate.idle();
  }

  /** {@link Delta}: the codec calls and map writes a record's steps spend, at 8 and 32 records. */
  async cost(): Promise<void> {
    const { lines, flat } = TailCost.lines();
    for (const line of lines) print(line);
    this.gate.check(flat, "tailcost: a push or replay step costs more a record at 32 than at 8");
  }

  /** {@link Delta}: a record that writes a field it does not name leaves the bounds its push held. */
  async raised(): Promise<void> {
    const { gate } = this;
    const writer = Writer.replica(randomBytes(16).toString("hex"));
    const named = new Tailing();
    named.logged(new Row(writer, 1, 0, new Seen([]), []), 1, false, true);
    const merged = new Handed().merge(named.delta).merge(new Tailing().delta);
    const raised = Tailing.decode(merged.wire);
    print(
      `  shown after the naming record ${named.shown.get(writer.hex)}, after the unnamed record's empty tail merged ${raised.shown.get(writer.hex)}`,
    );
    gate.check(
      raised.shown.get(writer.hex) === 1,
      `raised: the unnamed record's tail lowered shown from 1 to ${raised.shown.get(writer.hex)}`,
    );
    const a = await gate.note();
    await a.send([a.whole("abcdefgh", a.run)]);
    await gate.idle();
    await a.catchUp();
    const insert = (rank: number, text: string) =>
      a.edits([{ path: [], change: { kind: "insert", rank, text } }], a.run);
    const first = insert(8, "1");
    const side = {
      ...a.record(
        "notes:setRun",
        () => ({ id: a.id, plain: "side", run: a.run }),
        () => [],
      ),
      fields: [],
    };
    const records = [first, side, insert(0, "3")];
    const spent = await gate.spent(async () => {
      const answers = await a.send(records);
      print(`  answers ${answers.map(({ outcome }) => outcome).join(", ")}`);
    });
    const pushed = spent.get("embedded:push");
    const lines = pushed?.shown ?? [];
    for (const line of lines) print(`  ${line}`);
    const seen = new Map<string, number>();
    let regressed = 0;
    for (const line of lines) {
      const [handed = "", held = ""] = line.slice(line.indexOf(":") + 1).split("->");
      for (const [list, check] of [
        [handed, true],
        [held, false],
      ] as const)
        for (const part of list.trim().split(" ")) {
          const [field = "", counts = ""] = part.split("=");
          const shown = Number(counts.split("/")[0]);
          if (field === "" || Number.isNaN(shown)) continue;
          if (check && shown < (seen.get(field) ?? 0)) regressed += 1;
          if (!check) seen.set(field, Math.max(seen.get(field) ?? 0, shown));
        }
    }
    await gate.idle();
    await a.catchUp();
    const held = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    print(
      `  calls handed a tail whose shown fell below an earlier answer's: ${regressed}; the row holds ${JSON.stringify(held?.plain)}, the log ${JSON.stringify(a.text)}`,
    );
    gate.check(regressed === 0, `raised: ${regressed} calls were handed a tail with shown lowered`);
    gate.check(
      held?.plain === a.text,
      `raised: the row ${JSON.stringify(held?.plain)} and the log ${JSON.stringify(a.text)} differ`,
    );
  }

  /** {@link Frontier} */
  async honest(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    await a.send([a.whole("ab")]);
    await gate.idle();
    await a.catchUp();
    const insert = (rank: number, text: string) =>
      a.edits([{ path: [], change: { kind: "insert", rank, text } }]);
    const answers = await a.send([
      insert(2, "c"),
      { ...insert(3, "d"), failed: "the device's call failed untyped" },
    ]);
    await gate.idle();
    await a.catchUp();
    answers.push(...(await a.send([insert(0, "e")])));
    const closed = answers.flatMap((answer, at) =>
      answer.fields?.some(({ field, row }) => field === a.ref && row !== undefined) === true
        ? [at]
        : [],
    );
    await gate.idle();
    await a.catchUp();
    const held = (await gate.hosted.query(row, { id: a.id })) as { plain?: string } | null;
    print(
      `  answers ${answers.map(({ outcome }) => outcome).join(", ")}; rows the deployment closed: ${closed.length}; the row holds ${JSON.stringify(held?.plain)}`,
    );
    gate.check(
      answers[0]?.outcome === "merge" && answers[2]?.outcome === "merge",
      `honest: answered ${answers.map(({ outcome }) => outcome).join(", ")}`,
    );
    gate.check(closed.length === 0, `honest: the deployment closed records ${closed.join(", ")}`);
    gate.check(
      held?.plain === "eabc" && held.plain === a.text,
      `honest: the row holds ${JSON.stringify(held?.plain)}, the writer ${JSON.stringify(a.text)}`,
    );
  }

  /** {@link Frontier}: wall time on a shared machine, so reported and never checked. */
  async closure(): Promise<void> {
    const { gate } = this;
    for (const count of [32, 256]) {
      const a = await gate.note();
      let text = "";
      const records: Record<string, unknown>[] = [];
      for (let at = 0; at < count; at += 1) {
        text += "t";
        records.push(a.whole(text));
      }
      const spent = await gate.spent(async () => {
        await a.send(records);
      });
      const pushed = spent.get("embedded:push");
      print(
        `  ${count} records in ${pushed?.runs ?? 0} pushes: ${((pushed?.seconds ?? 0) * 1000).toFixed(0)} ms, ${(((pushed?.seconds ?? 0) * 1000) / count).toFixed(2)} ms a record`,
      );
      FieldLog.table(spent);
    }
  }

  /**
   * {@link Absorbed}: at N and 10N records of one letter throughout, the rows a record is
   * handed, the units it is handed and the runs a slot holds, each counted the same
   * at both; and the tail bytes a record gains per earlier record, from the push's one line.
   */
  async tailrows(): Promise<void> {
    const { gate } = this;
    const each = new Map<number, readonly number[]>();
    for (const count of [30, 300]) {
      const a = await gate.note();
      const records = Array.from({ length: count }, (_, at) =>
        a.whole(at % 2 === 0 ? "a" : "b", at === count - 1 ? "absorbgate-end" : "absorbgate"),
      );
      const events = await gate.traced(async () => {
        await a.send(records);
      });
      const line = events
        .flatMap((event) => (Array.isArray(event.logLines) ? event.logLines : []))
        .map((held: unknown): unknown =>
          typeof held === "object" && held !== null ? Reflect.get(held, "messages") : undefined,
        )
        .find(
          (messages): messages is unknown[] =>
            Array.isArray(messages) && String(messages[0]).includes("embedded-bench-absorb"),
        );
      const [calls = 0, tails = 0, views = 0, own = 0, runs = 0, units = 0] = (line ?? [])
        .slice(1)
        .map((held) => Number(String(held).replaceAll("'", "")));
      gate.check(line !== undefined, `tailrows: ${count} records logged no absorb line`);
      each.set(count, [tails / count, own, units / count, runs]);
      print(
        `  ${count} records, ${calls} calls, ${views} record runs: ${tails} tail bytes, ${(tails / count).toFixed(0)} a record; at most ${own} rows handed to a record, ${(units / count).toFixed(1)} units handed a record, at most ${runs} runs a slot; the last record's tail parts ${typeof line?.[7] === "string" ? line[7].replaceAll("'", "") : ""}`,
      );
    }
    const [bytes30 = 0, own30 = 0, units30 = 0, runs30 = 0] = each.get(30) ?? [];
    const [bytes300 = 0, own300 = 0, units300 = 0, runs300 = 0] = each.get(300) ?? [];
    const slope = (bytes300 - bytes30) / 135;
    print(
      `  per earlier record: ${slope.toFixed(2)} tail bytes; units a record ${(units300 / Math.max(units30, 1)).toFixed(2)}x, runs a slot ${runs30} and ${runs300}`,
    );
    gate.check(own30 <= 2 && own300 <= 2, `tailrows: a record was handed ${own300} rows`);
    gate.check(
      units300 <= 1.5 * units30,
      `tailrows: units a record at 300 are ${(units300 / Math.max(units30, 1)).toFixed(2)}x 30's`,
    );
    gate.check(runs300 <= runs30 + 2, `tailrows: a slot holds ${runs300} runs at 300`);
    gate.red(
      "dtailrows",
      slope < 1,
      `tailrows: a record's tail grows ${slope.toFixed(2)} bytes per earlier record (the chain's text)`,
    );
  }

  /**
   * {@link Unwritten}, {@link Absorbed}: one writer's rows write key `a`, then `b`, then `a`, on a
   * field whose `b` only a settled row it never saw reached; its views at the first two of them,
   * past a tail whose ranges absorb both, read what they read with no tail.
   */
  async reach(): Promise<void> {
    const { gate } = this;
    const field = schema.analysis.storeSchema.tables
      .find(({ name }) => name === "kinds")
      ?.mergeFields?.find(({ field: named }) => named === "pair");
    if (field === undefined) throw new Error("no pair field");
    const kind = Kinds.of(field);
    const id = String(await gate.hosted.mutation(seedKinds, { run: `reach-${Date.now()}` }));
    await gate.idle();
    const [x, w] = [0, 1].map(() => new Author(gate, id, undefined, "kinds", "pair", kind));
    if (x === undefined || w === undefined) return;
    await x.catchUp();
    await w.catchUp();
    const seeded = x.put({ b: "old" });
    print(`  the settled row's ops ${FieldGates.#ops(seeded)}`);
    await x.send([seeded]);
    await gate.idle();
    await w.send([w.put({ a: "" })]);
    await gate.idle();
    const job: unknown = await gate.hosted.mutation(hold, { field: w.ref });
    const records = [
      w.put({ a: "x" }),
      w.put({ a: "x", b: "n" }),
      w.put({ a: "xy", b: "n" }),
      w.put({ a: "xyz", b: "n" }),
    ];
    print(`  the writer's ops ${records.map((record) => FieldGates.#ops(record)).join("; ")}`);
    const answers = await w.send(records);
    const at = (counter: number): ArrayBuffer => {
      const view = new View();
      view.raise(w.writer.hex, counter);
      return view.bytes;
    };
    const read = async (after: number, tail?: Tailed) =>
      await gate.hosted.query(viewed, {
        field: w.ref,
        kind,
        after: at(after),
        ...(tail === undefined ? {} : { tail }),
      });
    const handed = new Handed().merge((await read(5)).tail);
    const row = (await gate.hosted.query(paired, { id }))?.pair;
    const ranges = (handed.wire.absorbed ?? []).map(
      ({ slot, after, through }) =>
        `${slot} (${View.decode(after).get(w.writer.hex)}, ${View.decode(through).get(w.writer.hex)}]`,
    );
    const kept = handed.wire.rows.map(({ row: held }) => Row.decode(new Uint8Array(held)).counter);
    print(
      `  answers ${answers.map(({ outcome }) => outcome).join(", ")}; the row holds ${canonicalJson(row)}; absorbed ${ranges.join(", ")}; rows kept ${kept.join(", ")}`,
    );
    for (const counter of [2, 3]) {
      const absorbed = await read(counter, handed.wire);
      const plain = await read(counter);
      const [past, alone] = [absorbed, plain].map(({ cuts }) =>
        canonicalJson(Cuts.apply(row, cuts)),
      );
      print(`  at the writer's row ${counter}: past the tail ${past}, with no tail ${alone}`);
      gate.check(!plain.below && !absorbed.below, `reach: the view at ${counter} stood below`);
      gate.check(
        past === alone,
        `reach: at ${counter} past the absorbing tail the view reads ${past}, with no tail ${alone}`,
      );
    }
    await gate.hosted.mutation(release, {
      job,
      table: w.table,
      rowId: w.id,
      field: w.field,
      ref: w.ref,
    });
    await gate.idle();
  }
}
