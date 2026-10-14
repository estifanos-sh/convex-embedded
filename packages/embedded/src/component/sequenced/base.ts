import { EmbeddedInvariantError } from "../../lib/error";
import { Hasher, Hex } from "../../lib/digest";
import { Keyed } from "../../lib/domain";
import { Writer } from "../../sequence/id";
import type { Own } from "../../sequence/lanes";
import { decodeEdits } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { State } from "../../sequence/state";
import { Delta, scalars } from "../../sequence/text/delta";
import { type Pending, Push, Record } from "../../sequence/text/push";
import type { Doc, QueryCtx } from "../server";
import type { Based } from "./answers";
import { Bytes } from "./bytes";
import { Copy } from "./copy";
import { Fields, type Row } from "./fields";
import { Log } from "./log";
import { Owns } from "./owns";
import { Rows } from "./rows";
import { Secret } from "./secret";
import { Placements } from "./placements";
import { States } from "./states";
import { Versions } from "./versions";
import { View, type Viewed } from "./view";

/** A record of the batch whose `B` is read, as it merges when its push runs, by field. */
export type Batched =
  | { readonly kind: "text"; readonly pending: Pending }
  | { readonly kind: "state"; readonly own: Own };

/** The key a batched record's write of one field is held under. */
export function batchedKey(counter: number, field: string): string {
  return `${counter}\u0000${field}`;
}

/**
 * A field's `B` as the last read of it in a batch's prepare folded it: the pending list it read
 * (one list, grown by each batch-mate), how much of it was folded, the base, and the fold.
 */
type Fold = {
  readonly pending: readonly number[];
  readonly folded: number;
  readonly base: number;
} & (
  | { readonly kind: "text"; readonly text: string; readonly needs: number }
  | { readonly kind: "state"; readonly viewed: Viewed }
);

/**
 * `B` for a record queued for the sequencer (protocol §4.2, §4.4): canonical at its authored base,
 * from the immutable copy (a text's) or bases (any other kind's), and its writer's earlier records
 * as they settled on top: a merged record as authored, a Head'ed one as the deployment wrote it,
 * which is its Head entry; a `none` or rejected record wrote no row and folds nothing. That is
 * Convex's in-order mutation semantics. Those records are the writer's entries the log holds past
 * the base through its tail (`Placements`), which its device stops naming once the feed brings
 * them, and then `pending`, the records it names whose entries no log row holds yet. The read
 * conflicts with no other push and with no sequencer batch, and costs the log between the
 * branch's floor and the writer's tail and its pending records, never more. It is handed to the push that compiles
 * against it sealed as a `base-token`, which names the writer, the field, the base, the oldest
 * seq its placement reads and what `B` holds.
 */
export class Base {
  /** Each field's last fold, which a later batch-mate's read of the field carries on from. */
  readonly #folds = new Map<string, Fold>();

  constructor(
    private readonly db: QueryCtx["db"],
    /** None before any field exists: no head stands to seal a `B` of. */
    private readonly secret: Uint8Array | undefined,
  ) {}

  static async open(this: void, db: QueryCtx["db"]): Promise<Base> {
    return new Base(db, await Secret.find(db));
  }

  seal(writer: Uint8Array, field: string, read: Omit<Based, "token">): string {
    if (this.secret === undefined)
      throw new EmbeddedInvariantError("sequencer: a base sealed before any field");
    const hasher = Hasher.keyed(Keyed.BASE_TOKEN, this.secret)
      .bytes(writer)
      .text(field)
      .fixed(Bytes.u64(read.base))
      .fixed(Bytes.u64(read.needs));
    if (read.text !== undefined) hasher.fixed(Uint8Array.of(0)).text(read.text);
    else
      hasher
        .fixed(Uint8Array.of(1))
        .bytes(Bytes.of(read.state ?? new ArrayBuffer(0)))
        .bytes(Bytes.of(read.fixes ?? new ArrayBuffer(0)));
    return Hex.encode(hasher.finish());
  }

  /**
   * Refuses a `B` this deployment did not hand over for this writer and field. An unsealed one is
   * a field's empty `B` before its head exists (`empty`), which its writer starts.
   */
  verify(writer: Uint8Array, field: string, read: Based): void {
    if (read.token !== "" && this.seal(writer, field, read) !== read.token)
      throw new EmbeddedInvariantError("sequencer: a push's base is not the one handed over");
  }

  /**
   * `B` of `field` (of `kind`, a text when absent) at `base`; a pending record of the same batch
   * is taken from `batch` as it will merge, not read. A batch's prepare hands every record one
   * pending list that grows by each batch-mate, so a read of a field the batch read before folds
   * on only the batch-mates since, each as its device authored it on the `B` before it.
   */
  async read(
    field: string,
    kind: Kind | undefined,
    writer: Uint8Array,
    base: number,
    pending: readonly number[],
    batch: ReadonlyMap<string, Batched>,
  ): Promise<Based> {
    const more = this.#more(field, base, pending, batch);
    const unsealed =
      more ??
      (kind === undefined || kind.kind === "text"
        ? await this.#text(field, writer, base, pending, batch)
        : await this.#state(field, kind, writer, base, pending, batch));

    return { ...unsealed, token: this.seal(writer, field, unsealed) };
  }

  /** The last fold of `field` carried on over the batch-mates `pending` gained since. */
  #more(
    field: string,
    base: number,
    pending: readonly number[],
    batch: ReadonlyMap<string, Batched>,
  ): Omit<Based, "token"> | undefined {
    const held = this.#folds.get(field);
    if (held === undefined || held.pending !== pending || held.base !== base) return undefined;
    let fold: Fold = held;
    for (const counter of pending.slice(held.folded)) {
      const mate = batch.get(batchedKey(counter, field));
      if (mate === undefined) continue;
      if (mate.kind === "text" && fold.kind === "text" && mate.pending.base === base) {
        const delta = mate.pending.changes.reduce(
          (sum, change) => sum.compose(Delta.of(change)),
          new Delta(),
        );
        fold = { ...fold, text: delta.apply(fold.text) };
      } else if (mate.kind === "state" && fold.kind === "state") {
        const viewed = View.more(fold.viewed, mate.own);
        if (viewed === undefined) return undefined;
        fold = { ...fold, viewed };
      } else return undefined;
    }
    return this.#hold(field, pending, base, fold);
  }

  /** Keep `fold` as `field`'s last, and answer its `B`. */
  #hold(field: string, pending: readonly number[], base: number, fold: Fold): Omit<Based, "token"> {
    this.#folds.set(field, { ...fold, pending, folded: pending.length, base });
    if (fold.kind === "text") return { base, text: fold.text, needs: fold.needs };
    return {
      base: fold.viewed.base,
      state: Bytes.buffer(States.encode(fold.viewed.state)),
      fixes: Bytes.buffer(Owns.fixes(fold.viewed.fixes)),
      needs: fold.viewed.needs,
    };
  }

  /**
   * `B` of a field no head row holds yet: empty, at seq 0, and unsealed: it names nothing the
   * deployment holds, and a write on it starts the field, which a head that exists refuses.
   */
  static empty(this: void, kind: Kind | undefined): Based {
    return kind === undefined || kind.kind === "text"
      ? { base: 0, text: "", needs: 0, token: "" }
      : {
          base: 0,
          state: Bytes.buffer(States.encode(new State(kind))),
          fixes: Bytes.buffer(Owns.fixes([])),
          needs: 0,
          token: "",
        };
  }

  /**
   * `writer`'s own entries in `field` past `after` that its device may have taken off its pending
   * list, oldest first: among its records below the lowest pending one that writes the field
   * (`held`, by position in `pending`, or a batch-mate), whose entries reach the device in seq
   * order. They are read by where each was placed, so the read costs those entries and the pages
   * holding them, never the other writers' entries between them.
   */
  async #past(
    field: string,
    writer: Uint8Array,
    pending: readonly number[],
    held: readonly (unknown | undefined)[],
    batch: ReadonlyMap<string, Batched>,
    after: number,
  ): Promise<Row[]> {
    const writes = pending.filter(
      (counter, at) => held[at] !== undefined || batch.has(batchedKey(counter, field)),
    );
    const below = writes.length === 0 ? Number.POSITIVE_INFINITY : Math.min(...writes);
    const seqs = await new Placements(this.db).past(field, new Writer(writer).hex, below, after);
    return await new Log(this.db, field).at(seqs);
  }

  /**
   * The writer's settled writes of `field` under each of `pending` the batch does not hold, by
   * position: merged as authored, or the Head the deployment wrote for it, as its record row holds
   * it. They are read in one range of the writer's records, never one read a counter.
   */
  async #records(
    writer: Uint8Array,
    field: string,
    pending: readonly number[],
    batch: ReadonlyMap<string, Batched>,
  ): Promise<(Doc<"records"> | undefined)[]> {
    const wanted = pending.filter((counter) => !batch.has(batchedKey(counter, field)));
    if (wanted.length === 0) return pending.map(() => undefined);
    const held = new Map<number, Doc<"records">>();
    for await (const record of this.db
      .query("records")
      .withIndex("by_hex_and_counter_and_field", (q) =>
        q
          .eq("hex", new Writer(writer).hex)
          .gte("counter", Math.min(...wanted))
          .lte("counter", Math.max(...wanted)),
      ))
      if (record.field === field) held.set(record.counter, record);
    return pending.map((counter) =>
      batch.has(batchedKey(counter, field)) ? undefined : held.get(counter),
    );
  }

  async #text(
    field: string,
    writer: Uint8Array,
    base: number,
    pending: readonly number[],
    batch: ReadonlyMap<string, Batched>,
  ): Promise<Omit<Based, "token">> {
    const db = this.db;
    const hex = new Writer(writer).hex;
    const copy = new Copy(db, field);
    const [read, held] = await Promise.all([
      copy.text(base),
      this.#records(writer, field, pending, batch),
    ]);
    // A base the copy no longer keeps (its device fell that far behind) is read at the oldest it
    // does, as the deployment rebuilds there: the record is judged on what the field still holds,
    // and its `B` names that seq, so it settles Head where the bytes alone would match.
    let at = base;
    let text = read;
    if (text === undefined) {
      const oldest = await copy.oldest();
      if (oldest === undefined || oldest <= base)
        throw new EmbeddedInvariantError("sequencer: a base below the copy's oldest");
      at = oldest;
      text = await copy.text(at);
      if (text === undefined) throw new EmbeddedInvariantError("sequencer: the copy's oldest base");
    }
    const past = (await this.#past(field, writer, pending, held, batch, base))
      .filter((row) => row.seq > at)
      .map(Fields.logged);
    const records: Pending[] = [];
    const settled = new Set<number>();
    for (const logged of past)
      if (Push.mine(logged, hex)) {
        records.push(Push.settled(logged));
        settled.add(logged.head?.counter ?? logged.counter);
      }
    for (const [at, counter] of pending.entries()) {
      const batched = batch.get(batchedKey(counter, field));
      const record = held[at];
      if (settled.has(counter)) continue;
      if (batched !== undefined) {
        if (batched.kind === "text") records.push(batched.pending);
      } else if (record !== undefined)
        records.push({
          merged: record.merged,
          base: record.base,
          clock: record.clock,
          changes: Record.parse(Bytes.of(record.changes)),
          removed: record.removed,
        });
    }
    if (records.length === 0)
      return this.#hold(field, pending, at, {
        pending,
        folded: 0,
        base: at,
        kind: "text",
        text,
        needs: at,
      });
    // A record standing below the oldest seq the copy keeps stands, on the branch, on the state
    // there, as the deployment's view clamps it.
    const standing = records.map((record) => ({ ...record, base: Math.max(record.base, at) }));
    const from = Math.min(...standing.map((record) => record.base));
    const rows = new Rows(db, field, at);
    const floor = Push.floor(writer, from, await rows.since(from), at);
    let length: number | undefined;
    if (floor - 1 === at) length = scalars(text);
    else if (floor - 1 === 0) length = scalars((await new Copy(db, field).text(0)) ?? "");
    else length = (await rows.at(floor - 1))?.length;
    if (length === undefined) throw new EmbeddedInvariantError("sequencer: a branch below the log");
    const logged = await rows.since(floor - 1);
    const ahead = Push.ahead(writer, at, text, { length, logged, floor }, standing);
    // The sequencer places this record on its writer's branch from the oldest of these bases: the
    // log must keep it until then.
    return this.#hold(field, pending, at, {
      pending,
      folded: 0,
      base: at,
      kind: "text",
      text: ahead,
      needs: Math.min(at, floor - 1),
    });
  }

  async #state(
    field: string,
    kind: Kind,
    writer: Uint8Array,
    base: number,
    pending: readonly number[],
    batch: ReadonlyMap<string, Batched>,
  ): Promise<Omit<Based, "token">> {
    const author = new Writer(writer);
    const rows = await this.#records(writer, field, pending, batch);
    const owns: Own[] = [];
    for (const [at, counter] of pending.entries()) {
      const held = batch.get(batchedKey(counter, field));
      const record = rows[at];
      if (held !== undefined) {
        if (held.kind === "state") owns.push(held.own);
      } else if (record !== undefined)
        owns.push({
          counter,
          base: record.base,
          clock: record.merged ? record.clock : 0,
          writer: record.merged ? author : Writer.head(author, counter),
          edits: decodeEdits(Bytes.of(record.changes)),
          fixes: record.fixes === undefined ? [] : Owns.parse(Bytes.of(record.fixes)),
        });
    }
    const past = await this.#past(field, writer, pending, rows, batch, base);
    const viewed = await new View(new Versions(this.db, field, kind)).read(
      author,
      base,
      past,
      owns,
    );
    return this.#hold(field, pending, base, { pending, folded: 0, base, kind: "state", viewed });
  }
}
