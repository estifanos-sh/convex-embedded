import { makeFunctionReference } from "convex/server";

import { randomBytes } from "node:crypto";

import { canonicalJson } from "../../src/lib/hash";
import { Minted } from "../../src/lib/minted";
import { Kinds } from "../../src/server/kinds";
import schema from "../linear/convex/schema";

import { number, record, text } from "../../src/lib/record";
import { Author, FieldLog } from "./fieldlog";
import type { Deferred } from "../../../../docs/spec/fields/log.yaml";
import type { Lag } from "../../../../docs/spec/fields/sequencer.yaml";

const row = makeFunctionReference<"query">("fieldlog:row");
const hold = makeFunctionReference<"mutation">("fieldlog:hold");
const release = makeFunctionReference<"mutation">("fieldlog:release");
const removals = makeFunctionReference<"query">("notes:removals");
const kindRow = makeFunctionReference<"query">("fieldlog:kind");
const seedKinds = makeFunctionReference<"mutation">("kinds:seed");

const PUSH = "embedded:push";
const SETTLE = "_embedded/transport/_settle:run";
const WRITERS = 3;
const EDITS = 600;
const CUTS = [1, 8, 64] as const;
const REMOVING = 5;
const CAUGHT = 4;
const LINEAR = 1.5;

type Event = Record<string, unknown>;

const print = (line: string): void => {
  process.stdout.write(`${line}\n`);
};

const id = (event: Event): string => (text(event.identifier) ?? "").replace(/\.js:/, ":");

const source = (event: Event): string =>
  (text(record(event.occInfo)?.writeSource) ?? "").replace(/\.js:/, ":");

const ok = (event: Event): boolean => !event.occInfo && !event.error;

/** What the pushes of a window spent, from the function log's completions. */
class Calls {
  readonly attempts: number;
  readonly calls: number;
  readonly succeeded: number;
  readonly conflicted: number;
  readonly settled: number;
  readonly failed: number;
  readonly settles: number;
  readonly folds: number;

  constructor(events: readonly Event[]) {
    const pushes = events.filter((event) => id(event) === PUSH);
    const settles = events.filter((event) => id(event) === SETTLE);
    this.attempts = pushes.length;
    this.calls = new Set(pushes.map(({ requestId }) => String(requestId))).size;
    this.succeeded = pushes.filter(ok).length;
    this.conflicted = pushes.filter(({ occInfo }) => Boolean(occInfo)).length;
    this.settled = pushes.filter((event) => source(event).endsWith(SETTLE)).length;
    this.failed = pushes.filter(
      ({ error, willRetry }) => Boolean(error) && willRetry !== true,
    ).length;
    this.settles = settles.length;
    this.folds = settles.filter((event) => ok(event) && Calls.hands(event)).length;
  }

  static hands(this: void, event: Event): boolean {
    return JSON.stringify(event.logLines ?? []).includes("fields/hand");
  }

  get perCall(): number {
    return this.attempts / Math.max(1, this.succeeded);
  }
}

/** {@link Deferred}, {@link Lag} */
export class FieldCut {
  constructor(private readonly gate: FieldLog) {}

  static sections(gate: FieldLog): readonly (readonly [string, () => Promise<void>])[] {
    const cut = new FieldCut(gate);
    return [
      [`cut: ${WRITERS} writers of one note at ${CUTS.join(", ")} records a call`, () => cut.cut()],
      ["cut lag: a removal's push leaves its row to the settle", () => cut.lag()],
      ["cut shapes: a plain write read by the next record of its call", () => cut.beside()],
      ["cut shapes: a deferred delete of another collaborative row", () => cut.dropped()],
      ["cut shapes: a deferred insert whose id the value holds", () => cut.adopted()],
    ];
  }

  /** One keystroke at the end of `author`'s text, every `REMOVING`th a backspace. */
  static #edit(this: void, author: Author, at: number): Record<string, unknown> {
    const chars = Array.from(author.text);
    const removing = at % REMOVING === REMOVING - 1 && chars.length > 0;
    const text = removing ? "" : String.fromCharCode(97 + (at % 26));
    const pos = removing ? chars.length - 1 : chars.length;
    const next = [...chars.slice(0, pos), text].join("");
    return author.record(
      "notes:edit",
      () => ({ id: author.id, pos, remove: removing ? 1 : 0, text, plain: true }),
      (frontier, counter, clock) =>
        author.fold.write(frontier, [author.writer, counter], [author.writer, clock], next),
    );
  }

  /** `records` sent as a device sends them: a call that fails goes again in halves. */
  static async #send(
    this: void,
    author: Author,
    records: readonly Record<string, unknown>[],
  ): Promise<number> {
    const left = records.filter(({ counter }) => Number(counter) > author.acked);
    if (left.length === 0) return 0;
    try {
      await author.send(left);
      return 0;
    } catch (error) {
      if (left.length === 1) throw error;
      const half = Math.ceil(left.length / 2);
      return (
        1 +
        (await FieldCut.#send(author, left.slice(0, half))) +
        (await FieldCut.#send(author, left.slice(half)))
      );
    }
  }

  async cut(): Promise<void> {
    const { gate } = this;
    const spent = new Map<number, Calls>();
    for (const records of CUTS) {
      const first = await gate.note();
      const writers = [first];
      for (let at = 1; at < WRITERS; at += 1) {
        const other = new Author(gate, first.id, first.cap);
        await other.catchUp();
        writers.push(other);
      }
      let halved = 0;
      const events = await gate.traced(async () => {
        await Promise.all(
          writers.map(async (author) => {
            const edits = Math.ceil(EDITS / WRITERS);
            for (let at = 0, call = 0; at < edits; call += 1) {
              const batch: Record<string, unknown>[] = [];
              for (; batch.length < records && at < edits; at += 1)
                batch.push(FieldCut.#edit(author, at));
              halved += await FieldCut.#send(author, batch);
              if (call % CAUGHT === CAUGHT - 1) await author.catchUp();
            }
          }),
        );
      });
      const held = new Calls(events);
      spent.set(records, held);
      const sent = Math.ceil(EDITS / WRITERS) * WRITERS;
      print(
        `  ${records} a call: ${sent} records, ${held.attempts} push attempts over ${held.calls} calls, ${held.succeeded} succeeded (${(sent / Math.max(1, held.succeeded)).toFixed(2)} records each), ${held.conflicted} conflicted, ${held.settled} by a settle, ${held.failed} failed, ${halved} halved; ${held.settles} settle runs, ${held.folds} folding`,
      );
      gate.check(held.settled === 0, `cut ${records}: ${held.settled} pushes lost to a settle`);
      gate.check(held.failed === 0, `cut ${records}: ${held.failed} pushes failed their retries`);
      for (const author of writers) await gate.converged(author, `cut ${records}`);
    }
    const [single, ...rest] = CUTS.map((records) => spent.get(records)?.perCall ?? 0);
    const largest = rest.at(-1) ?? 0;
    print(
      `  attempts per successful call: ${CUTS.map((records) => `${records}: ${(spent.get(records)?.perCall ?? 0).toFixed(2)}`).join(", ")}`,
    );
    gate.check(
      largest <= LINEAR * (single ?? 0),
      `cut: ${largest.toFixed(2)} attempts per call at ${CUTS.at(-1)} records, ${single?.toFixed(2)} at one`,
    );
  }

  async lag(): Promise<void> {
    const { gate } = this;
    const author = await gate.note();
    await author.send([0, 1, 2].map((at) => FieldCut.#edit(author, at)));
    await gate.idle();
    const plain = async (): Promise<string | undefined> =>
      text(record(await gate.hosted.query(row, { id: author.id }))?.plain);
    const removed = async (): Promise<number> => {
      const held: unknown = await gate.hosted.query(removals, { run: author.run });
      return Array.isArray(held) ? held.length : 0;
    };
    const before = await plain();
    const job: unknown = await gate.hosted.mutation(hold, { field: author.ref });
    const answers = await author.send(
      [3, 4, 5, 6, 7, 8, 9].map((at) => FieldCut.#edit(author, at)),
    );
    const shown = await plain();
    const taken = await removed();
    print(
      `  held: ${answers.length} records answered ${answers.map(({ outcome }) => outcome).join(",")}; the row "${shown}" (before "${before}"), ${taken} removals`,
    );
    gate.check(
      shown === before,
      `cut lag: the push wrote the row's collaborative value: "${shown}", before "${before}"`,
    );
    gate.check(taken === 2, `cut lag: ${taken} removals committed in the push, 2 written`);
    await gate.hosted.mutation(release, {
      job,
      table: author.table,
      rowId: author.id,
      field: author.field,
      ref: author.ref,
    });
    await gate.idle();
    const settled = await plain();
    gate.check(
      settled === author.text,
      `cut lag: after the settle the row holds "${settled}", the records wrote "${author.text}"`,
    );
    const events = await gate.traced(async () => {
      await author.send([10, 11, 14].map((at) => FieldCut.#edit(author, at)));
    });
    const sorted = [...events].sort((a, b) => Number(a.timestamp) - Number(b.timestamp));
    const pushed = sorted.findIndex((event) => id(event) === PUSH && ok(event));
    const next = sorted.slice(pushed + 1).find((event) => id(event) === SETTLE && ok(event));
    const folded = next !== undefined && Calls.hands(next);
    const writes = number(record(next?.usageStats)?.databaseWriteDocuments) ?? 0;
    print(
      `  unheld: the first settle after the push ${folded ? "folded" : "did not fold"}, ${writes} documents written; the row "${await plain()}", the records "${author.text}"`,
    );
    gate.check(folded, "cut lag: the first settle after a removal's push did not fold it");
    await gate.converged(author, "cut lag");
  }

  async beside(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    const b = await gate.note();
    const twin = new Author(
      gate,
      b.id,
      b.cap,
      undefined,
      undefined,
      undefined,
      undefined,
      b.upTo,
      undefined,
      a.replicaId,
    );
    await twin.catchUp();
    const moved = `${b.run}-moved`;
    const first = a.record(
      "notes:beside",
      (written) => ({ id: a.id, plain: written, other: b.id, run: moved }),
      (frontier, counter, clock) =>
        a.fold.write(frontier, [a.writer, counter], [a.writer, clock], `${a.text}x`),
    );
    twin.counter = a.counter;
    twin.clock = a.clock;
    const second = twin.record(
      "notes:suffix",
      () => ({ id: b.id }),
      (frontier, counter, clock) =>
        twin.fold.write(
          frontier,
          [twin.writer, counter],
          [twin.writer, clock],
          `${twin.text}${moved}`,
        ),
    );
    a.counter = twin.counter;
    a.clock = twin.clock;
    const answers = await a.send([first, second]);
    await gate.idle();
    const held = record(await gate.hosted.query(row, { id: b.id }));
    print(
      `  one call: ${answers.map(({ outcome }) => outcome).join(",")}; the other row "${text(held?.plain)}" under run ${text(held?.run)}`,
    );
    gate.check(
      answers.every(({ outcome }) => outcome === "merge"),
      `cut shapes beside: answered ${answers.map(({ outcome }) => outcome).join(",")}`,
    );
    gate.check(
      text(held?.plain) === twin.text && text(held?.run) === moved,
      `cut shapes beside: the row holds "${text(held?.plain)}" under ${text(held?.run)}, the records "${twin.text}" under ${moved}`,
    );
    await gate.converged(a, "cut shapes beside");
    await gate.converged(twin, "cut shapes beside, the other row");
  }

  async dropped(): Promise<void> {
    const { gate } = this;
    const a = await gate.note();
    const c = await gate.note();
    const answers = await a.send([
      a.record(
        "notes:dropBeside",
        (written) => ({ id: a.id, plain: written, drop: c.id }),
        (frontier, counter, clock) =>
          a.fold.write(frontier, [a.writer, counter], [a.writer, clock], `${a.text}y`),
      ),
    ]);
    await gate.idle();
    const gone = (await gate.hosted.query(row, { id: c.id })) === null;
    print(
      `  answered ${answers.map(({ outcome }) => outcome).join(",")}; the other row gone: ${gone}`,
    );
    gate.check(
      answers.every(({ outcome }) => outcome === "merge"),
      `cut shapes dropped: answered ${answers.map(({ outcome }) => outcome).join(",")}`,
    );
    gate.check(gone, "cut shapes dropped: the deleted row stands");
    await gate.converged(a, "cut shapes dropped");
  }

  async adopted(): Promise<void> {
    const { gate } = this;
    const field = schema.analysis.storeSchema.tables
      .find(({ name }) => name === "kinds")
      ?.mergeFields?.find(({ field: named }) => named === "nested");
    if (field === undefined) throw new Error("no field nested");
    for (const together of [false, true]) {
      const run = `adopted-${randomBytes(4).toString("hex")}`;
      const id = String(await gate.hosted.mutation(seedKinds, { run }));
      await gate.idle();
      const make = async (): Promise<Author> => {
        const author = new Author(gate, id, undefined, "kinds", "nested", Kinds.of(field));
        await author.catchUp();
        return author;
      };
      const a = await make();
      const lineage = Minted.text(
        "notes",
        Uint8Array.of(...randomBytes(8), 0, 0, 0, 0, 0, 0, 0, 1),
      );
      const before = record(a.fold.value(undefined)) ?? {};
      const held = before.ids;
      const next = { ...before, ids: [...(Array.isArray(held) ? held : []), lineage] };
      const write = (name: string, args: Record<string, unknown>): Record<string, unknown> =>
        a.record(
          name,
          () => args,
          (frontier, counter, clock) =>
            a.fold.write(frontier, [a.writer, counter], [a.writer, clock], next),
          next,
        );
      const inserts = [{ ordinal: 0, table: "notes", localId: lineage }];
      const records = together
        ? [{ ...write("kinds:adopt", { id, run }), inserts }]
        : [
            {
              ...a.record(
                "notes:create",
                () => ({}),
                () => [],
              ),
              fields: [],
              inserts,
            },
            write("kinds:put", { id, field: "nested", value: next }),
          ];
      const answers = await a.send(records);
      await gate.idle();
      const hosted = answers[0]?.effects?.inserts?.[0]?.id ?? "";
      const stored = record(record(await gate.hosted.query(kindRow, { id }))?.nested)?.ids;
      const folded = record((await make()).fold.value(undefined))?.ids;
      const label = together
        ? "one record inserts and places"
        : "a record places what one before it inserted";
      const outcomes = answers.map(({ outcome }) => outcome).join(",");
      print(
        `  ${label}: answered ${outcomes}; the row's ids ${canonicalJson(stored ?? null)}, hosted ${hosted}; the log folds to ${canonicalJson(folded ?? null)}`,
      );
      if (together)
        gate.red(
          "dsettle",
          outcomes === "merge",
          `cut shapes adopted, ${label}: answered ${outcomes}`,
        );
      else
        gate.check(
          answers.at(-1)?.outcome === "merge",
          `cut shapes adopted, ${label}: answered ${outcomes}`,
        );
      gate.check(
        hosted !== "" && canonicalJson(stored ?? null) === canonicalJson([hosted]),
        `cut shapes adopted, ${label}: the row's ids ${canonicalJson(stored ?? null)}, the insert hosted ${hosted}`,
      );
      gate.check(
        canonicalJson(folded ?? null) === canonicalJson([lineage]),
        `cut shapes adopted, ${label}: the log folds to ${canonicalJson(folded ?? null)}, written ${lineage}`,
      );
    }
  }
}
