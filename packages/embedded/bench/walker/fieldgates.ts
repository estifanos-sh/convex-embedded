import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { randomBytes } from "node:crypto";

import { canonicalJson } from "../../src/lib/hash";
import { Minted } from "../../src/lib/minted";
import { Kinds } from "../../src/server/kinds";
import schema from "../linear/convex/schema";
import { Author, FieldLog } from "./fieldlog";
import type { Listed, Settled, Unplaced } from "../../../../docs/spec/fields/log.yaml";
import type { Shared } from "../../../../docs/spec/fields/lineage.yaml";
import type { Frontier } from "../../../../docs/spec/fields/merge.yaml";

const row = makeFunctionReference<"query">("fieldlog:row");
const kindRow = makeFunctionReference<"query">("fieldlog:kind");
const control = makeFunctionReference<"query">("fieldlog:control");
const hold = makeFunctionReference<"mutation">("fieldlog:hold");
const release = makeFunctionReference<"mutation">("fieldlog:release");
const seedKinds = makeFunctionReference<"mutation">("kinds:seed");

const CELL = 400_000;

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
}
