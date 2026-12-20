import type { Value } from "convex/values";

import { digest, fold, push, walk } from "../../src/component/fields";
import { Meter } from "../../src/component/meter";
import { type Cut, applyCuts } from "../../src/component/sequenced/cut";
import { Tail, type Tailed } from "../../src/component/sequenced/tail";
import { View } from "../../src/component/sequenced/view";
import { stamp, Author } from "../../src/component/sequenced/author";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { Domain } from "../../src/lib/domain";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { hashValue } from "../../src/lib/hash";
import { Fold } from "../../src/sequence/fold/field";
import { Row } from "../../src/sequence/fold/row";
import { Frontier } from "../../src/sequence/fold/frontier";
import { Writer } from "../../src/sequence/writer";
import type { Kind } from "../../src/sequence/schema";
import {
  type CrossAnswer,
  type CrossingArgs,
  Envelopes,
  type Stepped,
  stepValidator,
  steppedValidator,
} from "../../src/server/batch";
import { Crossed } from "../../src/server/crossed";
import { Paged } from "../../src/server/paged";
import { Transport } from "../../src/server/transport";
import { Ran } from "./ran";
import { Store } from "./store";
import type { Visits } from "./visits";
import { Waves } from "./waves";

const NOTHING = hashValue(Domain.PLAIN, null);
const HOST = Writer.replica(`a${"0".repeat(31)}`);
export const DEVICE = Writer.replica(`b${"0".repeat(31)}`);
const REPLICA = `b${"0".repeat(31)}`;
export const REF = "notes\u0000notes:1\u0000text";
const OWNER = { table: "notes", rowId: "notes:1", name: "text" };
const EMPTY: Tailed = {
  covered: new View().bytes,
  fixed: new View().bytes,
  shown: new View().bytes,
  rows: [],
};

export type Draw = (below: number) => number;

export interface Shape {
  readonly name: string;
  readonly kind: Kind;
  readonly seed: Value;
  readonly next: (held: Value, draw: Draw, k: number) => Value;
}

export interface Written {
  readonly row: Row;
  readonly before: Value;
  readonly after: Value;
  readonly counter: number;
  readonly clock: number;
  readonly headed?: boolean;
}

export interface Answered {
  readonly base: string;
  readonly through: string;
  readonly chained: boolean;
}

export interface Paths {
  readonly walk: Answered[];
  readonly view: Answered[];
  readonly ended: { walk?: string; view?: string };
  readonly handed: (Tailed | undefined)[];
  readonly rendered: (Cut[] | undefined)[];
  /** The value the walk's render of its first record leaves the row, and its view's. */
  readonly first: { readonly walk: string; readonly view: string };
  readonly walked: { readonly rendered?: Cut[]; readonly tail?: Tailed };
  readonly bytes: number;
}

export interface Pushed {
  readonly reads: number;
  readonly waves: number;
  readonly written: number;
  readonly answers: CrossAnswer["answers"];
  /** The digest the last of the push's log rows carries, where one rendered. */
  readonly digest?: string;
}

interface Viewed {
  readonly answers: Answered[];
  readonly ended?: string;
  readonly handed: (Tailed | undefined)[];
  readonly rendered: (Cut[] | undefined)[];
}

interface Render {
  readonly at: number;
  readonly cuts: Cut[];
  readonly stated: boolean;
}

export const digested = (value: Value | undefined): string =>
  hashValue(Domain.PLAIN, value ?? null);

const handler = async <T>(fn: object, ctx: unknown, args: unknown): Promise<T> =>
  await Reflect.apply(Reflect.get(fn, "_handler"), fn, [ctx, args]);

export class Walked {
  readonly store = new Store();
  readonly waves: Waves;
  readonly device: Fold;
  readonly host: Fold;
  readonly merged: Fold;
  stored: Value | undefined;
  readonly mismatches: string[] = [];
  #k = 0;
  #minted = 1;
  #hosted = 1;
  /** The host's last row the last fold folded. */
  #folded = 1;
  #known = 1;
  #seen = 0;
  #draw: Draw;
  #learning: Row[] = [];
  /** What the row showed at the last fold, and the rows merged since, in their order. */
  #shown: Uint8Array | undefined;
  #since: Row[] = [];

  private constructor(readonly shape: Shape) {
    this.waves = new Waves(this.store);
    this.device = new Fold(shape.kind, 3);
    this.host = new Fold(shape.kind, 3);
    this.merged = new Fold(shape.kind, 3);
    let seed = 12345;
    this.#draw = (below) => (seed = (Math.imul(seed, 1103515245) + 12345) >>> 0) % below;
  }

  static async open(shape: Shape): Promise<Walked> {
    const walked = new Walked(shape);
    await walked.store.run(async ({ db }) => {
      await db.insert("contracts", {
        wire: CURRENT_WIRE_CONTRACT_ID,
        status: { kind: "begun", epoch: "0".repeat(32), first: true },
      });
    });
    const ops = walked.device.write(undefined, [HOST, 1], [HOST, 1], shape.seed);
    for (const held of [walked.host, walked.merged])
      held.write(undefined, [HOST, 1], [HOST, 1], shape.seed);
    const at = await walked.#log(new Row(HOST, 1, 1, new Frontier([]), ops), false);
    for (const held of [walked.device, walked.host, walked.merged]) held.settle(HOST, 1, at);
    await walked.fold();
    return walked;
  }

  async hosting(next: (held: Value) => Value): Promise<void> {
    const counter = (this.#hosted += 1);
    const ops = this.host.write(
      undefined,
      [HOST, counter],
      [HOST, 100_000 + counter * 8_200],
      next(this.host.value(undefined)),
    );
    const frontier = new Frontier([
      [HOST, counter - 1],
      ...(this.#seen === 0 ? [] : [[DEVICE, this.#seen] as const]),
    ]);
    const at = await this.#log(new Row(HOST, counter, 1, frontier, ops), true);
    this.host.settle(HOST, counter, at);
    const row = new Row(HOST, counter, at, frontier, ops);
    this.merged.apply(row);
    this.#since.push(row);
    this.#learning.push(row);
  }

  learn(): void {
    for (const row of this.#learning.splice(0)) {
      this.device.apply(row);
      this.#known = row.counter;
    }
  }

  records(count: number, headed = false): Written[] {
    const out: Written[] = [];
    for (let at = 0; at < count; at++) {
      const k = (this.#k += 1);
      const before = this.device.value(undefined);
      const ops = this.device.write(
        undefined,
        [DEVICE, k],
        [DEVICE, this.#minted],
        this.shape.next(before, this.#draw, k),
      );
      const after = this.device.value(undefined);
      const frontier = new Frontier([
        [HOST, this.#known],
        ...(k === 1 ? [] : [[DEVICE, k - 1] as const]),
      ]);
      out.push({
        row: new Row(DEVICE, k, Number.MAX_SAFE_INTEGER, frontier, ops),
        before,
        after,
        counter: k - 1,
        clock: this.#minted,
        headed: headed && at === 0,
      });
      this.#minted += 8;
    }
    return out;
  }

  async answer(records: readonly Written[], both: boolean, visits?: Visits): Promise<Paths> {
    return await this.store.run(async (ctx, snapshot) => {
      const held = (await handler<string | null>(digest, ctx, { field: REF })) ?? NOTHING;
      const walked = await this.#walk(ctx, snapshot, held, records).finally(() => visits?.close());
      const viewed: Viewed = both
        ? await this.#view(ctx, snapshot, held, records)
        : { answers: [], handed: [], rendered: [] };
      return {
        walk: walked.answers,
        view: viewed.answers,
        ended: {
          ...(walked.ended === undefined ? {} : { walk: walked.ended }),
          ...(viewed.ended === undefined ? {} : { view: viewed.ended }),
        },
        handed: viewed.handed,
        rendered: viewed.rendered,
        first: {
          walk: JSON.stringify(
            walked.first === undefined ? null : applyCuts(this.stored, walked.first),
          ),
          view: JSON.stringify(
            viewed.rendered[0] === undefined ? null : applyCuts(this.stored, viewed.rendered[0]),
          ),
        },
        walked: {
          ...(walked.first === undefined ? {} : { rendered: walked.first }),
          ...(walked.tail === undefined ? {} : { tail: walked.tail }),
        },
        bytes: walked.bytes,
      };
    });
  }

  async first(
    ctx: object,
    snapshot: bigint,
    records: readonly Written[],
  ): Promise<{ rendered?: Cut[]; tail?: Tailed }> {
    const held = (await handler<string | null>(digest, ctx, { field: REF })) ?? NOTHING;
    const { first, tail } = await this.#walk(ctx, snapshot, held, records);
    return {
      ...(first === undefined ? {} : { rendered: first }),
      ...(tail === undefined ? {} : { tail }),
    };
  }

  async #walk(
    ctx: unknown,
    snapshot: bigint,
    held: string,
    records: readonly Written[],
  ): Promise<{
    answers: Answered[];
    ended?: string;
    bytes: number;
    first?: Cut[] | undefined;
    tail?: Tailed | undefined;
  }> {
    const out = await this.#walked(ctx, snapshot, held, records);
    const answers: Answered[] = [];
    const heads = this.#heads(records);
    let value = this.stored;
    for (const [at, record] of out.records.entries()) {
      const cuts = record[0];
      const written = records[at];
      if (cuts === undefined || written === undefined) break;
      const base = applyCuts(cuts.chained ? value : this.stored, cuts.step);
      const through = applyCuts(cuts.chained ? base : this.stored, cuts.own);
      if (cuts.chained) value = through;
      answers.push(this.#held("walk", at, written, heads[at], base, through, cuts.chained));
    }
    return {
      answers,
      ...(out.ended === undefined ? {} : { ended: out.ended }),
      first: out.records[0]?.[0]?.rendered,
      tail: out.records[0]?.[0]?.tail,
      bytes: JSON.stringify(out.records, (_, held: unknown) =>
        typeof held === "bigint" ? held.toString() : held,
      ).length,
    };
  }

  async #walked(
    ctx: unknown,
    snapshot: bigint,
    held: string,
    records: readonly Written[],
  ): Promise<{
    records: { step: Cut[]; own: Cut[]; chained: boolean; rendered?: Cut[]; tail?: Tailed }[][];
    ended?: string;
  }> {
    return await handler(walk, ctx, {
      writer: DEVICE.bytes.slice().buffer,
      at: snapshot,
      inserting: [],
      fields: [{ field: REF, kind: this.shape.kind, digest: held }],
      records: records.map((written) => ({
        counter: written.counter,
        clock: written.clock,
        minted: 8,
        seq: written.counter + 1,
        rows: [{ field: 0, row: Walked.sent(written).encode().slice().buffer }],
      })),
    });
  }

  /** The records a walk of `records` answers, and why it ended, its cuts unapplied. */
  async walk(records: readonly Written[]): Promise<{ answered: number; ended?: string }> {
    return await this.store.run(async (ctx, snapshot) => {
      const held = (await handler<string | null>(digest, ctx, { field: REF })) ?? NOTHING;
      const { records: answered, ended } = await this.#walked(ctx, snapshot, held, records);
      return { answered: answered.length, ...(ended === undefined ? {} : { ended }) };
    });
  }

  async #view(
    ctx: object,
    snapshot: bigint,
    held: string,
    records: readonly Written[],
  ): Promise<Viewed> {
    const out: {
      fields: { cuts: Cut[]; through?: Cut[]; handed?: Tailed; rendered?: Cut[] }[];
      ended?: string;
    } = await Ran.run(
      ctx,
      records.map((written) => ({
        field: REF,
        kind: this.shape.kind,
        after: new View(Walked.sent(written).frontier).bytes,
        holds: { digest: held },
        at: snapshot,
        row: Walked.sent(written).encode().slice().buffer,
      })),
      {
        writer: DEVICE.bytes.slice().buffer,
        at: snapshot,
        records: records.map(({ counter, clock }) => ({
          asks: 1,
          counter,
          clock,
          minted: 8,
          seq: counter + 1,
          inserting: [],
        })),
      },
    );
    const answers: Answered[] = [];
    const heads = this.#heads(records);
    for (const [at, seen] of out.fields.entries()) {
      const written = records[at];
      if (written === undefined) break;
      const base = applyCuts(this.stored, seen.cuts);
      const through = applyCuts(this.stored, seen.through ?? []);
      answers.push(this.#held("view", at, written, heads[at], base, through, false));
    }
    return {
      answers,
      ...(out.ended === undefined ? {} : { ended: out.ended }),
      handed: out.fields.map(({ handed }) => handed),
      rendered: out.fields.map(({ rendered }) => rendered),
    };
  }

  /** Each record's head as the walk and the view answer it (docs/spec/fields/merge.yaml, Reads):
   * what the row renders, then its writer's rows the record's frontier names and the call's
   * earlier records, its own row applied there; another writer's rows past the last fold are not
   * in it, whatever the frontier names. */
  #heads(records: readonly Written[]): { before: string; after: string }[] {
    const head = Fold.decode(this.shape.kind, 3, this.#shown ?? this.merged.encode());
    for (const row of this.#since) head.apply(row);
    let own = 0;
    const at = (counter: number): Frontier =>
      new Frontier([
        [HOST, this.#folded],
        [DEVICE, counter],
      ]);
    return records.map((written) => {
      const sent = Walked.sent(written);
      own = Math.max(own, this.#seen, sent.frontier.get(DEVICE));
      const before = digested(head.value(at(own)));
      head.apply(sent);
      own = Math.max(own, sent.counter);
      return { before, after: digested(head.value(at(own))) };
    });
  }

  #held(
    path: string,
    at: number,
    { counter }: Written,
    head: { before: string; after: string } | undefined,
    base: Value | undefined,
    through: Value | undefined,
    chained: boolean,
  ): Answered {
    const answered = { base: digested(base), through: digested(through), chained };
    if (answered.base !== head?.before)
      this.mismatches.push(`${path} record ${at} (counter ${counter}): base is not the device's`);
    if (answered.through !== head?.after)
      this.mismatches.push(`${path} record ${at} (counter ${counter}): not faithful`);
    return answered;
  }

  async push(
    records: readonly Written[],
    handed:
      | readonly (Tailed | undefined)[]
      | ((ctx: object, snapshot: bigint) => Promise<readonly (Tailed | undefined)[]>) = [],
    rendering?: Render,
    heads: ReadonlySet<number> = new Set(),
  ): Promise<Pushed> {
    const before = {
      reads: this.waves.reads,
      waves: this.waves.waves,
      written: this.waves.written,
    };
    let at = 0;
    const out: CrossAnswer = await this.store.run(async (ctx, snapshot) => {
      at = stamp(snapshot);
      const tails = typeof handed === "function" ? await handed(ctx, snapshot) : handed;
      const envelope = ({ counter, clock }: Written) => ({
        functionName: "notes:edit",
        args: { id: OWNER.rowId },
        counter,
        clock,
        minted: 8,
        fields: [],
        logicalFingerprint: "walked",
        mutationTime: 1,
        randomSeed: "seed",
        inserts: "",
        schedules: [],
        uploads: [],
        files: [],
        revisionCheckpoints: [],
      });
      const logs = new Map(
        records.map((written, at) => {
          const { counter, clock } = written;
          const renders = rendering?.at === at;
          const rendered = renders ? applyCuts(this.stored, rendering.cuts) : undefined;
          const log: Stepped["push"] = {
            writer: DEVICE.bytes.slice().buffer,
            root: REPLICA,
            envelope: new Envelopes(REPLICA, CURRENT_WIRE_CONTRACT_ID).encode(envelope(written)),
            clock,
            minted: 8,
            rows: [Walked.sent(written).encode().slice().buffer],
            acked: (records[0]?.counter ?? 0) - 1,
            epoch: null,
            outcome: "merge",
            effects: { inserts: "", schedules: [], uploads: [], revisions: [] },
            filed: [],
            seq: counter + 1,
            fields: [
              {
                field: REF,
                owner: OWNER,
                kind: this.shape.kind,
                started: true,
                at: 0,
                ...(heads.has(at)
                  ? {
                      compile: {
                        head: written.before,
                        digest: digested(written.before),
                        written: written.after,
                      },
                    }
                  : {}),
                ...(renders
                  ? {
                      rendered: rendering.cuts,
                      ...(rendering.stated ? { digest: digested(rendered) } : {}),
                      held: {
                        digest: digested(rendered),
                        unmoved: digested(rendered) === digested(this.stored),
                      },
                    }
                  : {}),
              },
            ],
            rendering: renders || heads.has(at),
            fence: [],
            bump: [],
            tails: [{ field: REF, tail: tails[at] ?? EMPTY }],
            adopted: [],
          };
          return [counter, log];
        }),
      );
      const crossing: CrossingArgs = {
        epoch: null,
        replicaId: REPLICA,
        replicaRoot: REPLICA,
        acked: (records[0]?.counter ?? 0) - 1,
        contractId: CURRENT_WIRE_CONTRACT_ID,
        records: records.map((written) => ({ pushed: envelope(written) })),
        steps: [{ module: new Transport("notes:edit").module, handle: "function://walked" }],
        places: Paged.encode([]),
        rows: Paged.encode([]),
        audiences: [],
      };
      const stepping = {
        ...ctx,
        runMutation: async (_handle: unknown, args: unknown): Promise<unknown> => {
          const step = Crossed.decode(stepValidator(), Reflect.get(Object(args), Transport.FIELD));
          const log = logs.get(step.pushed.counter);
          if (log === undefined)
            throw new EmbeddedInvariantError(`walked: a step of no record ${step.pushed.counter}`);
          const stepped: Stepped = {
            push: log,
            woken: [],
            kinds: [],
            fresh: [],
            digests: [],
            rows: [],
            written: [],
            named: [],
            numbers: [],
            roots: [],
            unmetered: Meter.UNREAD,
            contexts: 0,
            dropped: [],
            owed: [],
          };
          return Crossed.encode(steppedValidator(), stepped);
        },
      };
      return await handler(push, stepping, crossing);
    });
    if (rendering !== undefined) this.stored = applyCuts(this.stored, rendering.cuts);
    for (const { row } of records.filter(({ headed }) => headed === true)) {
      const logged = [...this.store.table("fieldLog").values()].find(
        (doc) => doc.writer === DEVICE.hex && doc.counter === row.counter,
      );
      const bytes = logged?.row;
      const closed = bytes instanceof ArrayBuffer ? Row.decode(new Uint8Array(bytes)) : undefined;
      if (closed === undefined) this.mismatches.push(`push logged no row at ${row.counter}`);
      if (closed !== undefined && closed.frontier.get(DEVICE) < row.counter - 1)
        this.mismatches.push(
          `push closed counter ${row.counter} at its writer's ${closed.frontier.get(DEVICE)}, not its last row ${row.counter - 1}`,
        );
    }
    for (const { row } of records) {
      const learned = new Row(DEVICE, row.counter, at, row.frontier, row.ops);
      this.device.settle(DEVICE, row.counter, at);
      this.host.apply(learned);
      this.merged.apply(learned);
      this.#since.push(learned);
      this.#seen = row.counter;
    }
    const counters = new Set(records.map(({ counter }) => counter));
    const digest = [...this.store.table("fieldLog").values()]
      .filter((doc) => doc.writer === DEVICE.hex && counters.has(Number(doc.counter)))
      .map((doc) => doc.digest)
      .filter((held): held is string => typeof held === "string")
      .at(-1);
    return {
      reads: this.waves.reads - before.reads,
      waves: this.waves.waves - before.waves,
      written: this.waves.written - before.written,
      answers: out.answers,
      ...(digest === undefined ? {} : { digest }),
    };
  }

  static sent(this: void, { row, headed }: Written): Row {
    if (headed !== true) return row;
    const others = row.frontier.entries.filter(([writer]) => writer.hex !== DEVICE.hex);
    return new Row(row.writer, row.counter, row.stamp, new Frontier(others), row.ops);
  }

  async fold(): Promise<void> {
    for (let more = true; more;) {
      const folded: { more: boolean; fields: { cuts: Cut[] }[] } = await this.store.run(
        async (ctx) => {
          const seen = (await handler<string | null>(digest, ctx, { field: REF })) ?? NOTHING;
          return await handler(fold, ctx, {
            table: OWNER.table,
            rowId: OWNER.rowId,
            fields: [{ name: OWNER.name, kind: this.shape.kind, seen, held: { heads: [] } }],
          });
        },
      );
      more = folded.more;
      this.stored = applyCuts(this.stored, folded.fields[0]?.cuts ?? []);
    }
    this.#shown = this.merged.encode();
    this.#since = [];
    this.#folded = this.#hosted;
    const merged = JSON.stringify(this.merged.value(undefined));
    const stored = JSON.stringify(this.stored ?? null);
    if (stored !== merged)
      this.mismatches.push(
        `fold after counter ${this.#k}: the stored value (${stored.length} B) is not the merge (${merged.length} B)`,
      );
  }

  async digest(): Promise<string> {
    return await this.store.run(
      async (ctx) => (await handler<string | null>(digest, ctx, { field: REF })) ?? NOTHING,
    );
  }

  async #log(row: Row, started: boolean): Promise<number> {
    return await this.store.run(async ({ db }, snapshot) => {
      const writing: Author = Reflect.construct(Author, [db, snapshot]);
      const logged = new Row(row.writer, row.counter, stamp(snapshot), row.frontier, row.ops);
      await writing.defer(
        { field: REF, kind: this.shape.kind, started, owner: OWNER },
        logged,
        1,
        new Tail(),
      );
      return logged.stamp;
    });
  }
}
