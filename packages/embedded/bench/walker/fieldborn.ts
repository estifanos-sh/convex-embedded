import { makeFunctionReference } from "convex/server";
import { ConvexError, type Value } from "convex/values";

import { randomBytes } from "node:crypto";

import { Lineage } from "../../src/component/sequenced/lineage";
import { Same } from "../../src/component/sequenced/same";
import { Domain } from "../../src/lib/domain";
import { canonicalJson, hashValue } from "../../src/lib/hash";
import { Minted } from "../../src/lib/minted";
import { Frontier, Row } from "../../src/sequence/fold/row";
import { Id } from "../../src/sequence/id";
import { Kinds } from "../../src/server/kinds";
import schema from "../linear/convex/schema";
import { Author, FieldLog } from "./fieldlog";
import type { Born, Inserted, Once, Removed } from "../../../../docs/spec/fields/log.yaml";

const row = makeFunctionReference<"query">("borns:row");
const rows = makeFunctionReference<"query">("borns:rows");
const kick = makeFunctionReference<"mutation">("fieldlog:kick");
const digest = makeFunctionReference<"query">("fieldlog:digest");
const control = makeFunctionReference<"query">("fieldlog:control");
const grant = makeFunctionReference<"mutation">("fieldlog:grant");
const hostedInsert = makeFunctionReference<"mutation">("borns:insert");
const unset = makeFunctionReference<"mutation">("borns:unset");
const insertUnset = makeFunctionReference<"mutation">("borns:insertUnset");
const pad = makeFunctionReference<"mutation">("borns:pad");
const push = makeFunctionReference<"mutation">("embedded:push");

const VALUES = {
  text: { last: "written", next: "written and pushed" },
  doc: {
    last: { items: [{ n: 0 }, { n: 1 }] },
    next: { items: [{ n: 0 }, { n: 1 }, { n: 2 }] },
  },
  count: { last: 5, next: 6 },
} as const;

const LEFT = 40;

const EMPTY = { text: "", doc: {}, count: 0 } as const;

type Field = keyof typeof VALUES;
type How = "patch" | "replace" | "mixed" | "omitted" | "nested" | "joined" | "alone";

const EVERY: readonly (readonly [Field, How])[] = (["text", "doc", "count"] as const).flatMap(
  (field) =>
    (["patch", "replace", "mixed", "omitted"] as const).map((how) => [field, how] as const),
);
const JOINED: readonly (readonly [Field, How])[] = [
  ["text", "nested"],
  ["text", "joined"],
];

interface Answered {
  outcome?: string;
  rows?: { op: string; fields?: Record<string, Value> }[];
  effects?: { inserts: { id: string }[] };
  error?: { code?: string; refusal?: string };
}

const print = (line: string): void => {
  process.stdout.write(`${line}\n`);
};

/** {@link Inserted}, {@link Born} */
export class FieldBorn {
  #runs = 0;

  constructor(private readonly gate: FieldLog) {}

  static sections(gate: FieldLog): readonly (readonly [string, () => Promise<void>])[] {
    const born = new FieldBorn(gate);
    return [
      ["inserted: a write after an insert, hosted", () => born.hosted(EVERY)],
      ["inserted: a write after an insert, replayed", () => born.replayed(EVERY)],
      ["inserted: nested, hosted", () => born.hosted(JOINED)],
      ["inserted: nested, replayed", () => born.replayed(JOINED)],
      ["inserted: the insert alone, replayed, adds no patch", () => born.alone()],
      ["parity: a removed field, hosted", () => born.removed()],
      ["parity: a born fold's reads, by boundary", () => born.boundaries()],
      ["born: a deferred row after a born row in one call", () => born.deferred()],
      ["born: a forged row its view cannot place", () => born.forged()],
      ["born: a fold past the hold", () => born.held()],
    ];
  }

  #kind(field: Field) {
    const declared = schema.analysis.storeSchema.tables
      .find(({ name }) => name === "borns")
      ?.mergeFields?.find(({ field: named }) => named === field);
    if (declared === undefined) throw new Error(`no borns.${field}`);
    return Kinds.of(declared);
  }

  #run(label: string): string {
    this.#runs += 1;
    return `${label}-${this.#runs}-${randomBytes(4).toString("hex")}`;
  }

  #local(): string {
    return Minted.text("borns", Uint8Array.of(...randomBytes(8), 0, 0, 0, 0, 0, 0, 0, 1));
  }

  #author(id: string, field: Field): Author {
    return new Author(this.gate, id, undefined, "borns", field, this.#kind(field));
  }

  #inserted(a: Author, run: string, how: How, field: Field): Record<string, unknown> {
    const { last } = VALUES[field];
    return {
      ...a.record(
        "borns:insert",
        () => ({ run, how, field, last }),
        (frontier, counter, clock) =>
          a.fold.write(frontier, [a.writer, counter], [a.writer, clock], last as Value),
        last as Value,
      ),
      inserts: [{ ordinal: 0, table: "borns", localId: a.id }],
    };
  }

  #put(a: Author, rowId: string, field: Field, value: Value): Record<string, unknown> {
    return a.record(
      "borns:put",
      () => ({ id: rowId, field, value }),
      (frontier, counter, clock) =>
        a.fold.write(frontier, [a.writer, counter], [a.writer, clock], value),
      value,
    );
  }

  async #row(id: string): Promise<Record<string, Value> | null> {
    return (await this.gate.hosted.query(row, { id })) as Record<string, Value> | null;
  }

  #same(field: Field, held: Value | undefined, want: Value, what: string): void {
    this.gate.check(
      held !== undefined && Same.value(this.#kind(field), held, want),
      `${what}: holds ${held === undefined ? "nothing" : canonicalJson(held)}, not ${canonicalJson(want)}`,
    );
  }

  async #after(id: string, field: Field, last: Value, next: Value, label: string): Promise<void> {
    const { gate } = this;
    const ref = Lineage.ref("borns", id, field);
    await gate.hosted.mutation(kick, { table: "borns", rowId: id, field, ref });
    await gate.idle();
    const settled = await this.#row(id);
    this.#same(field, settled?.[field], last, `${label}: the row past a settle`);
    const { cap, upTo } = (await gate.hosted.mutation(grant, { field: ref })) as {
      cap: string;
      upTo: bigint;
    };
    await gate.hosted.mutation(push, {
      request: {
        kind: "open",
        runtime: this.#runtime,
        epoch: gate.epoch,
        fields: [
          {
            table: "borns",
            rowId: id,
            field,
            digest: hashValue(Domain.PLAIN, settled?.[field] ?? null),
            cap,
            upTo,
          },
        ],
      },
    });
    const reader = this.#author(id, field);
    await reader.catchUp();
    this.#same(field, reader.fold.value(undefined), last, `${label}: a feed past the open`);
    const [answer] = (await reader.send([this.#put(reader, id, field, next)])) as Answered[];
    await gate.idle();
    const pushed = await this.#row(id);
    this.#same(field, pushed?.[field], next, `${label}: the row past a push (${answer?.outcome})`);
    const fresh = this.#author(id, field);
    await fresh.catchUp();
    this.#same(field, fresh.fold.value(undefined), next, `${label}: a fresh feed`);
    await this.#unwedged(ref, label);
  }

  async #unwedged(ref: string, label: string): Promise<void> {
    const failure = (await this.gate.hosted.query(control, { field: ref })) as {
      failure?: string;
    } | null;
    this.gate.check(failure?.failure === undefined, `${label}: wedged ${failure?.failure}`);
  }

  get #runtime(): unknown {
    return this.#author(this.#local(), "text").batch([]).request.runtime;
  }

  /** {@link Inserted} */
  async hosted(cases: readonly (readonly [Field, How])[]): Promise<void> {
    for (const [field, how] of cases) {
      const label = `hosted ${how} ${field}`;
      const { last, next } = VALUES[field];
      const id = (await this.gate.hosted.mutation(hostedInsert, {
        run: this.#run(how),
        how,
        field,
        last,
      })) as string;
      const held = await this.#row(id);
      print(`  ${label}: the row holds ${canonicalJson(held?.[field] ?? null)}`);
      this.#same(field, held?.[field], last as Value, `${label}: the row`);
      await this.#after(id, field, last as Value, next as Value, label);
    }
  }

  /** The fewest reads left that the push of a record spending all but `left` of them still fits. */
  async #fits(run: string, bare: boolean, field: Field): Promise<number> {
    const { gate } = this;
    let fitted = -1;
    for (let left = LEFT; left >= 0; left -= 1) {
      const a = this.#author(this.#local(), field);
      const last = VALUES[field].last as Value;
      const record = {
        ...a.record(
          "borns:spend",
          () => ({ run, field, last, left, ...(bare ? { bare } : {}) }),
          (frontier, counter, clock) =>
            a.fold.write(frontier, [a.writer, counter], [a.writer, clock], last),
          last,
        ),
        inserts: [{ ordinal: 0, table: "borns", localId: a.id }],
        ...(bare ? { fields: [] } : {}),
      };
      try {
        const { answers } = (await gate.hosted.mutation(push, a.batch([record]))) as {
          answers: Answered[];
        };
        if (answers[0]?.outcome !== "merge" && !bare) return fitted;
        fitted = left;
      } catch {
        return fitted;
      }
    }
    return fitted;
  }

  async boundaries(): Promise<void> {
    const run = this.#run("bounds");
    for (let at = 0; at < 10; at += 1) await this.gate.hosted.mutation(pad, { run, count: 1024 });
    const bare = await this.#fits(run, true, "text");
    for (const field of ["text", "doc", "count"] as const)
      print(
        `  fewest reads left that fit: ${bare} without a field, ${await this.#fits(run, false, field)} with a born ${field}`,
      );
  }

  /** {@link Removed} */
  async removed(): Promise<void> {
    const { gate } = this;
    for (const field of ["text", "doc", "count"] as const)
      for (const how of ["patch", "replace"] as const)
        for (const fresh of [true, false]) {
          const label = `removed ${how} ${field} ${fresh ? "in the insert's call" : "stored"}`;
          const { last } = VALUES[field];
          let id: string;
          try {
            if (fresh)
              id = (await gate.hosted.mutation(insertUnset, {
                run: this.#run(how),
                field,
                how,
                last,
              })) as string;
            else {
              id = (await gate.hosted.mutation(hostedInsert, {
                run: this.#run(how),
                how: "alone",
                field,
                last,
              })) as string;
              await gate.hosted.mutation(unset, { id, field, how });
            }
          } catch (error) {
            gate.fail(`${label}: threw ${String(error).slice(0, 240)}`);
            continue;
          }
          const held = await this.#row(id);
          print(`  ${label}: the row holds ${canonicalJson(held?.[field] ?? null)}`);
          const empty = EMPTY[field];
          this.#same(field, held?.[field], empty, `${label}: the row`);
          const ref = Lineage.ref("borns", id, field);
          await gate.hosted.mutation(kick, { table: "borns", rowId: id, field, ref });
          await gate.idle();
          const settled = await this.#row(id);
          this.#same(field, settled?.[field], empty, `${label}: the row past a settle`);
        }
  }

  /** {@link Inserted} */
  async replayed(cases: readonly (readonly [Field, How])[]): Promise<void> {
    const { gate } = this;
    for (const [field, how] of cases) {
      const label = `replayed ${how} ${field}`;
      const { last, next } = VALUES[field];
      const a = this.#author(this.#local(), field);
      const { answers } = (await gate.hosted.mutation(
        push,
        a.batch([this.#inserted(a, this.#run(how), how, field)]),
      )) as { answers: Answered[] };
      const [answer] = answers;
      const id = answer?.effects?.inserts[0]?.id;
      if (id === undefined) {
        gate.fail(`${label}: answered ${canonicalJson(answer as Value)}`);
        continue;
      }
      const held = await this.#row(id);
      const named = await gate.hosted.query(digest, { field: Lineage.ref("borns", id, field) });
      print(
        `  ${label}: ${answer?.outcome}, the row ${canonicalJson(held?.[field] ?? null)}, digest of the row ${named === hashValue(Domain.PLAIN, held?.[field] ?? null)}`,
      );
      gate.check(
        answer?.outcome === (how === "replace" ? "head" : "merge"),
        `${label}: answered ${answer?.outcome}`,
      );
      this.#same(field, held?.[field], last as Value, `${label}: the row`);
      this.#same(
        field,
        answer?.rows?.find(({ op }) => op === "put")?.fields?.[field],
        last as Value,
        `${label}: the answer's row`,
      );
      gate.check(
        named === hashValue(Domain.PLAIN, held?.[field] ?? null),
        `${label}: the digest does not hash what the row holds`,
      );
      await gate.idle();
      await this.#after(id, field, last as Value, next as Value, label);
    }
  }

  /** {@link Once} */
  async alone(): Promise<void> {
    const { gate } = this;
    const a = this.#author(this.#local(), "text");
    const record = this.#inserted(a, this.#run("alone"), "alone", "text");
    const spent = await gate.spent(async () => {
      await gate.hosted.mutation(push, a.batch([record]));
    });
    const held = spent.get("embedded:push");
    print(
      `  the push read ${held?.documents ?? "?"} documents, wrote ${held?.writes ?? "?"} bytes`,
    );
  }

  /** {@link Born} */
  async deferred(): Promise<void> {
    const { gate } = this;
    const a = this.#author(this.#local(), "text");
    const first = this.#inserted(a, this.#run("deferred"), "patch", "text");
    const later = this.#put(a, a.id, "text", VALUES.text.next);
    let answers: Answered[] = [];
    const events = await gate.traced(async () => {
      answers = (await a.send([first, later])) as Answered[];
    });
    const id = answers[0]?.effects?.inserts[0]?.id;
    if (id === undefined) return gate.fail(`deferred: answered ${canonicalJson(answers as Value)}`);
    const held = await this.#row(id);
    const ref = Lineage.ref("borns", id, "text");
    const named = await gate.hosted.query(digest, { field: ref });
    const reader = this.#author(id, "text");
    await reader.catchUp();
    const settles = events.filter((event) => JSON.stringify(event).includes("settle")).length;
    print(
      `  answers ${answers.map(({ outcome }) => outcome).join(", ")}; the row ${canonicalJson(held?.text ?? null)}, a feed ${reader.text}; ${settles} settle lines; the second record ${answers[1]?.rows?.length === 0 ? "deferred" : "rendered"}`,
    );
    gate.check(
      answers[0]?.outcome === "merge" && answers[1]?.outcome === "merge",
      `deferred: answered ${answers.map(({ outcome }) => outcome).join(", ")}`,
    );
    gate.check(answers[1]?.rows?.length === 0, "deferred: the second record did not defer");
    this.#same("text", held?.text, VALUES.text.next, "deferred: the row, woken");
    this.#same("text", reader.fold.value(undefined), VALUES.text.next, "deferred: a feed");
    gate.check(
      named === hashValue(Domain.PLAIN, held?.text ?? null),
      "deferred: the digest does not hash what the row holds",
    );
    await this.#unwedged(ref, "deferred");
  }

  /** {@link Born} */
  async forged(): Promise<void> {
    const { gate } = this;
    const a = this.#author(this.#local(), "text");
    const record = this.#inserted(a, this.#run("forged"), "patch", "text");
    const fields = record.fields as { row: ArrayBuffer }[];
    const held = fields[0];
    if (held === undefined) return gate.fail("forged: the record carries no row");
    const decoded = Row.decode(new Uint8Array(held.row));
    const nowhere = new Id(a.writer, 1 << 20);
    const ops = decoded.ops.map((op) =>
      op.form.kind === "insert" ? { ...op, form: { ...op.form, left: nowhere } } : op,
    );
    held.row = new Row(decoded.writer, decoded.counter, decoded.stamp, new Frontier(), ops)
      .encode()
      .slice().buffer;
    try {
      const { answers } = (await gate.hosted.mutation(push, a.batch([record]))) as {
        answers: Answered[];
      };
      const [answer] = answers;
      const id = answer?.effects?.inserts[0]?.id;
      print(`  answered ${answer?.outcome} ${canonicalJson((answer?.error ?? null) as Value)}`);
      if (answer?.outcome === "head" && id !== undefined) {
        await gate.idle();
        const after = await this.#row(id);
        this.#same("text", after?.text, VALUES.text.last, "forged: the Head's row");
        await this.#unwedged(Lineage.ref("borns", id, "text"), "forged");
        return;
      }
      gate.check(
        answer?.error !== undefined,
        `forged: answered ${answer?.outcome} with no typed refusal`,
      );
    } catch (error) {
      const data = error instanceof ConvexError ? (error.data as Answered["error"]) : undefined;
      print(`  the call failed ${canonicalJson((data ?? String(error).slice(0, 160)) as Value)}`);
      gate.check(data?.code !== undefined, `forged: the call failed untyped: ${String(error)}`);
    }
  }

  /** {@link Born} */
  async held(): Promise<void> {
    const { gate } = this;
    const run = this.#run("held");
    for (let at = 0; at < 10; at += 1) await gate.hosted.mutation(pad, { run, count: 1024 });
    for (let left = LEFT; left >= 0; left -= 1) {
      const a = this.#author(this.#local(), "text");
      const record = {
        ...a.record(
          "borns:spend",
          () => ({ run, field: "text", last: "spent", left }),
          (frontier, counter, clock) =>
            a.fold.write(frontier, [a.writer, counter], [a.writer, clock], "spent"),
          "spent",
        ),
        inserts: [{ ordinal: 0, table: "borns", localId: a.id }],
      };
      const before = ((await gate.hosted.query(rows, { run })) as unknown[]).length;
      try {
        const { answers } = (await gate.hosted.mutation(push, a.batch([record]))) as {
          answers: Answered[];
        };
        const [answer] = answers;
        if (answer?.outcome === "merge") continue;
        print(
          `  ${left} left: ${answer?.outcome} ${canonicalJson((answer?.error ?? null) as Value)}`,
        );
        const after = ((await gate.hosted.query(rows, { run })) as unknown[]).length;
        gate.check(
          answer?.error?.code === "EMBEDDED_INADMISSIBLE" &&
            answer.error.refusal === "limitExceeded",
          `held: refused ${canonicalJson((answer ?? null) as Value)}`,
        );
        gate.check(after === before, `held: ${after - before} rows outlived the refused record`);
        return;
      } catch (error) {
        return gate.fail(
          `held: a fold failed the call past its hold: ${String(error).slice(0, 200)}`,
        );
      }
    }
    gate.fail("held: every try fitted its fold");
  }
}
