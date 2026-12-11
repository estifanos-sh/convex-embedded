/**
 * The fold of a chunked field (build2.md §6, build3.md §1 and §3, build4.md §4, §8, §9, build5.md
 * §2 and §4): in one transaction it adopts an outside write first, finished under the bound on its
 * own so a device's seed of it is the state its records fold over ({@link Born}), then applies its
 * slice's records in cursor and counter order, each judged alone; a record that cannot apply on its own
 * cause is flipped, its ops and its correction removed together, and the rest stand at their keys
 * ("a flip is a later write of the field"). A retracted record applies nothing and never flips
 * ({@link Prepared}). It deletes each wholly folded row, a document its
 * slice's range read holds in the transaction's cache, and inserts one marker a row that flipped a
 * device's record, so an applied record is always in an unfolded row past the cursor, the head, or
 * a marker. Its slice's writers' dictionary entries are read together, one batch of reads (wfold.md
 * 6b). It writes a fresh version whenever the chunk state changed or the row's entry is not the
 * one the control last wrote there, and the row's value and entry only when one of them moved
 * ({@link Versioned}).
 */
import { ConvexError, type Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Writer as Bytes } from "../../lib/writer";
import type { Edited } from "../../sequence/chunk/fold";
import type { Op } from "../../sequence/chunk/op";
import type { Rank } from "../../sequence/chunk/rank";
import { type Kind, Schema } from "../../sequence/schema";
import type { Doc } from "../server";
import { Lines } from "../sequenced/lines";
import { Log, type Past } from "../sequenced/log";
import { type First, Field, type Judged, type Row, type Stored, type Written } from "./field";
import { Own } from "./own";
import { type Logged, Records } from "./records";
import { Bodies } from "./bodies";
import { Folds, type Landed } from "./folds";
import { type Fields, type Store, stored } from "./store";
import { type Cursor, FIRST, type Pair, UNFOLDED, type Version, sameVersion } from "./version";
import type {
  Collected,
  Hold,
  Prepared,
  Isolated,
  Named,
  Parted,
  Raw,
  Repointed,
  Reseeded,
  Settled,
  Slice,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Born, Last, Versioned } from "../../../../../docs/spec/fields/merge.yaml";
import type { Ranked } from "../../../../../docs/spec/sync/peers.yaml";
import type { Lag } from "../../../../../docs/spec/fields/sequencer.yaml";

/** Why a fold flips a record, and the code its marker carries (build4.md §4, build5.md §4.3). */
export const FLIPS = {
  /** An insert at a key the head holds. */
  held: "EMBEDDED_INVARIANT",
  /** Keyed against a first state the field did not start from (build4.md §8, Unlanded). */
  seed: "EMBEDDED_REJECTED",
  /** The value, or the row's document, would pass 1 MiB. */
  bound: "EMBEDDED_INADMISSIBLE",
  /** Its fold refused it: a tree past its depth (Depth). */
  limit: "EMBEDDED_INADMISSIBLE",
  /** Its field's row holds a value its kind does not take (Raw). */
  raw: "EMBEDDED_REJECTED",
  /** Its fold, a slice of it alone, broke an engine invariant ({@link Isolated}). */
  invariant: "EMBEDDED_INVARIANT",
} as const;
export type Flip = keyof typeof FLIPS;

/** {@link Settled}: the most rows one slice reads. */
export const ROWS = 1024;

/** The last commit timestamp a row can carry: a row the transaction itself inserted holds the
 * commit placeholder, which sorts at the int64 maximum, past it. */
const END = 2n ** 63n - 2n;

/** {@link Collected}: below every control counter, so a collection deletes every map the field
 * kept. */
const ALL = -1;

export interface Asked {
  readonly field: string;
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  /** The field's declared kind. */
  readonly kind: Kind;
  /** The row's collaborative value as the application row holds it; absent when the row is
   * gone. */
  readonly value?: Value;
  /** The bytes the row holds beside its value's, as Convex measures a document: the document bound
   * is the value plus them. */
  readonly rest: number;
  /** The row's `embedded` entry for the field. */
  readonly entry?: Version;
  /** {@link Slice}: the key of the row's log the fold folds through, a settle's cut over every
   * field of the row; none for a hold, which folds through its snapshot. */
  readonly cut?: Past;
  /** {@link Slice}: the field's chunk rows its row's walk read through `cut`, in cursor order, and
   * whether rows of the field past them may stand, which the fold takes in place of reading its
   * own; none for a fold that reads them. */
  readonly slice?: { readonly rows: readonly Doc<"chunkRows">[]; readonly more: boolean };
  /** The rows of the push this fold runs in, folded after the slice and never logged where they
   * fold ({@link Hold}). */
  readonly own?: readonly Owned[];
  /** The value a push's check judged its own records on, which its fold takes as the row's in
   * place of `value`, what the push's runs left in the row since: an unstarted field starts from
   * it, the seed its rows digest, and nothing those runs wrote is adopted as an outside write
   * ({@link Hold}). */
  readonly read?: Value;
  /** {@link Hold} */
  readonly digest?: string;
  /** {@link Hold} */
  readonly viewed?: number;
  /** {@link Hold} */
  readonly moved?: true;
  /** {@link Hold}: the pushing writer's dictionary index as the push's check read it on a
   * control at `version`, which the fold takes unread while the control stands there: only a fold
   * that moves the version writes an entry, and only a collection, which deletes the control,
   * removes one. */
  readonly named?: { readonly writer: string; readonly index: number; readonly version: Version };
}

/** A row of the push a fold runs in, as its log would write it ({@link Hold}). */
export interface Owned {
  readonly writer: string;
  readonly records: ArrayBuffer;
  readonly seed?: string;
  readonly pair?: Pair;
  readonly principal?: string;
}

export type Answer =
  | { readonly kind: "idle" }
  | {
      readonly kind: "folded";
      readonly value: Value;
      readonly version: Version;
      /** Whether the row takes `value`: its value moved, or its entry did; it takes `version`
       * from every fold (docs/spec/fields/merge.yaml, Versioned). */
      readonly shown: boolean;
      /** Whether the row takes `version`: every fold but a start that leaves its value as it stands
       * (docs/spec/fields/merge.yaml, Versioned, Assigned). */
      readonly entered: boolean;
      readonly records: number;
      readonly flipped: number;
      readonly more: boolean;
    }
  /** `more`: rows past the slice are left, which the handed link collects. */
  | { readonly kind: "collected"; readonly flipped: number; readonly more: boolean };

/** The next index the dictionary gives, and whether it was raised to the store's floor yet. */
interface Given {
  n: number;
  floored: boolean;
}

interface Flipped {
  readonly counter: number;
  readonly code: string;
}

const cursorPast = (row: Doc<"chunkRows">): Cursor => ({
  ts: typeof row.ts === "bigint" ? row.ts : 0n,
  seq: row.seq,
});

/** {@link Ranked}: the ranks a row of `room`'s records fold their held ops at, by counter, for
 * the records of `writer` at `counters` a frame of `room` made. */
export interface Roomed {
  ranks(
    writer: string,
    counters: readonly number[],
    room: string,
  ): Promise<ReadonlyMap<number, Rank>>;
}

export class Folder {
  #flips = 0;
  /** {@link Holding} */
  #wrote: { readonly control: Stored; readonly handed: string } | undefined;
  /** The field started in this fold: its dictionary holds no writer it did not give an index. */
  #born = false;
  /** The push's own rows folded ({@link Hold}). */
  #held = false;
  /** Each record this fold took in, applied or refused, in its order
   * (docs/spec/sync/peers.yaml, Ranked). */
  readonly #taken: { writer: string; counter: number }[] = [];
  /** Each writer's index, or none where the dictionary has none, read once a fold however many of
   * its rows the slice holds. */
  readonly #named = new Map<string, number | undefined>();
  readonly #landed: Landed[] = [];

  /** `rooms` is the room order of a room row's field, and `room` the room its row is in, none
   * for any other row's. */
  constructor(
    private readonly store: Store,
    private readonly rooms?: { readonly order: Roomed; readonly room: string },
  ) {}

  /** Each record this fold took in, applied or refused, in its order: what its unit's marks and
   * its cell's source name (docs/spec/sync/peers.yaml, Ranked). */
  get taken(): readonly { writer: string; counter: number }[] {
    return this.#taken;
  }

  /** Whether the fold applied the rows of the push it runs in, which the push then never logs. */
  get held(): boolean {
    return this.#held;
  }

  /** {@link Holding} */
  unmoved(seated?: string): boolean {
    return (
      this.#wrote !== undefined && this.#wrote.control.digest === (seated ?? this.#wrote.handed)
    );
  }

  /** `folded` without its value, for a row that holds it already ({@link Hold}). */
  static kept(
    this: void,
    { value: _, ...folded }: Extract<Answer, { kind: "folded" }>,
  ): Omit<Extract<Answer, { kind: "folded" }>, "value"> {
    return folded;
  }

  /** The dictionary entries of the writers not read yet, read together. */
  async #read(field: string, writers: Iterable<string>): Promise<void> {
    const unread = [...new Set(writers)].filter((writer) => !this.#named.has(writer));
    const named = this.#born
      ? []
      : await Promise.all(unread.map((writer) => this.store.name(field, writer)));
    for (const [at, writer] of unread.entries()) this.#named.set(writer, named[at]?.index);
  }

  /** The writer dictionary's index of `writer`, given now if it has none: past the store's
   * {@link Store.floor} unless it is an adoption's, whose index the field's chain names. */
  async #index(field: Field, writer: string, given: Given, adoption = false): Promise<number> {
    await this.#read(field.field, [writer]);
    const held = this.#named.get(writer);
    if (held !== undefined) return held;
    if (!adoption && !given.floored) {
      given.n = Math.max(given.n, await this.store.floor());
      given.floored = true;
    }
    const index = given.n++;
    await this.store.insert("chunkNames", {
      field: field.field,
      rowId: field.control.rowId,
      writer,
      index,
    });
    this.#named.set(writer, index);
    return index;
  }

  async #mark(row: Doc<"chunkRows">, flipped: readonly Flipped[]): Promise<void> {
    if (flipped.length === 0) return;
    this.#flips += flipped.length;
    if (row.hosted !== undefined) {
      console.log("embedded-flipped", row.field, JSON.stringify(flipped));
      return;
    }
    await this.store.insert("chunkMarkers", {
      writer: row.writer,
      field: row.field,
      flipped: [...flipped],
    });
    for (const { counter, code } of flipped) await this.store.flip(row.writer, counter, code);
  }

  /** {@link Collected} (build4.md §9): the field of a deleted row is collected, and every row it
   * still holds goes with it unflipped, its records spent as writes applied before the delete
   * ({@link Lag}). */
  async #orphans(asked: Asked, control: Stored | null): Promise<Answer> {
    if (control !== null) {
      for (const doc of await this.store.bodies(asked.field))
        await this.store.delete("chunkBodies", doc._id);
      if (control.parts !== undefined) {
        const bodies = new Bodies(this.store, asked.field);
        bodies.delete(0);
        await bodies.flush();
      }
      for (const doc of await this.store.maps(asked.field, ALL))
        await this.store.delete("chunkMaps", doc._id);
      for (const doc of await this.store.names(asked.field))
        await this.store.delete("chunkNames", doc._id);
      if (control.kept !== undefined) await new Folds(this.store).clear(asked.field);
      await this.store.delete("chunkHeads", control._id);
    }
    const rows = await this.store.rows(asked.field, UNFOLDED, this.store.snapshot, ROWS);
    for (const row of rows) await this.store.delete("chunkRows", row._id);
    return { kind: "collected", flipped: this.#flips, more: rows.length >= ROWS };
  }

  /** Starts an unstarted field from its row's value (build4.md §8): its control unwritten, which
   * the fold inserts once as it leaves it, its documents set through `bodies`, and the field over
   * them as it holds them, reading none back. */
  async #start(
    asked: Asked,
    value: Value,
    bodies: Bodies,
    seed?: string,
  ): Promise<{ control: Fields<"chunkHeads">; field: Field }> {
    const first = Field.first(asked, asked.kind, value, seed);
    const control = { ...first.control, ...bodies.state(first.state.encode(), undefined) };
    await this.#lay(first, asked.field);
    return { control, field: Field.seeded(this.store, first, asked.kind, value) };
  }

  /** {@link Named} */
  async #lay(first: First, field: string): Promise<void> {
    for (const { inc, map } of first.maps)
      await this.store.insert("chunkMaps", {
        field,
        inc,
        version: first.control.version.counter,
        map: stored(map),
      });
  }

  /** {@link Reseeded} */
  async #replace(field: string, control: Stored): Promise<void> {
    for (const doc of await this.store.bodies(field))
      if (doc.inc !== 0 && doc.inc <= control.next) await this.store.delete("chunkBodies", doc._id);
    for (const doc of await this.store.maps(field, ALL))
      if (doc.inc <= control.next) await this.store.delete("chunkMaps", doc._id);
  }

  /** `read`: the field's control as this transaction read it, read here when not given; one read
   * before a failed isolated fold still stands, for that fold rolled back. `refused`: the flip the
   * slice's one record takes unapplied, its isolated fold having failed on it ({@link Isolated}).
   * A row value its kind does not take is adopted whole, and every record flips while it stands
   * ({@link Raw}). A row value the control does not render was written outside: the fold lays the
   * first state of that value past the control and folds the rows on it, a row logged on the
   * state it replaced folding to nothing, for that write overwrote it ({@link Reseeded}). */
  async run(asked: Asked, read?: Stored | null, refused?: Flip): Promise<Answer> {
    const stored = read === undefined ? await this.store.head(asked.field) : read;
    const born = stored === null;
    if (asked.named !== undefined && sameVersion(asked.named.version, FIRST))
      throw new EmbeddedInvariantError("chunked: a dictionary index taken at the first version");
    if (
      stored !== null &&
      asked.named !== undefined &&
      sameVersion(stored.version, asked.named.version)
    )
      this.#named.set(asked.named.writer, asked.named.index);
    const bodies = new Bodies(this.store, asked.field, born);
    const own = asked.own ?? [];
    let opened: { control: Fields<"chunkHeads">; field: Field | undefined };
    if (stored === null) {
      if (asked.value === undefined) return await this.#orphans(asked, null);
      if (
        own.length === 0 &&
        (asked.slice === undefined
          ? (await this.store.oldest(asked.field, UNFOLDED)) === null
          : asked.slice.rows.length === 0)
      )
        return { kind: "idle" };
      opened = await this.#start(asked, asked.read ?? asked.value, bodies, asked.digest);
      this.#born = true;
    } else {
      if (asked.value === undefined) return await this.#orphans(asked, stored);
      const read =
        asked.read !== undefined &&
        (asked.viewed === undefined || asked.viewed === stored.version.counter)
          ? asked.read
          : asked.value;
      const row: Row =
        read === (asked.read ?? asked.value)
          ? { kind: "value", value: read, digest: asked.digest }
          : { kind: "value", value: read };
      opened = {
        control: stored,
        field: await Field.open(this.store, asked.field, asked.kind, row, stored),
      };
    }
    const { control, field } = opened;
    if (field === undefined) throw new EmbeddedInvariantError("chunked: a control unread");
    if (asked.value === undefined) return await this.#orphans(asked, stored);
    const given: Given = { n: field.control.writers, floored: false };
    const counter = field.control.version.counter + 1;
    const from =
      asked.read !== undefined &&
      (stored === null || asked.viewed === undefined || asked.viewed === control.version.counter)
        ? asked.read
        : asked.value;
    if (from === (asked.read ?? asked.value)) field.digest(from, asked.digest);
    await field.adopted(from);
    const laid = Schema.unnamed(field.kind, from)
      ? field.digest(await field.value(from))
      : undefined;
    const first = stored === null ? undefined : field.first;
    if (stored !== null && first !== undefined) {
      await this.#replace(asked.field, stored);
      await this.#lay(first, asked.field);
    }
    const chain = field.chain;
    for (const adoption of chain)
      if ((await this.#index(field, adoption.writer.hex, given, true)) !== adoption.index)
        throw new EmbeddedInvariantError("chunked: an adoption's index given apart");
    let changed = first !== undefined || (field.raw && field.digest(from) !== control.digest);
    if (chain.length > 0) {
      await this.#write(
        field,
        await field.finish(counter),
        field.state.head !== undefined,
        bodies,
        counter,
      );
      changed = true;
    }
    const ordered = own.some((row) => !Folder.#commutes(field.kind, row));
    const rows =
      asked.slice === undefined
        ? await this.store.rows(
            asked.field,
            control.cursor,
            ordered ? END : this.store.snapshot,
            ROWS,
          )
        : asked.slice.rows.filter((row) => Log.order(cursorPast(row), control.cursor) > 0);
    await this.#read(
      asked.field,
      rows.map((row) => row.writer),
    );
    let cursor: Cursor = control.cursor;
    let applied = 0;
    let more = asked.slice?.more ?? rows.length >= ROWS;
    const bound = LIMITS.documentBytes - asked.rest;
    for (const row of rows) {
      const own = await this.#index(field, row.writer, given);
      const decoded = Records.decode(row.records, row.writer);
      const records = decoded.records;
      const rooms = await this.#rooms(row.writer, records);
      const resumed = row.ts === control.cursor.ts && row.seq === control.cursor.seq + 1;
      const through = (resumed ? control.cursor.through : undefined) ?? Number.NEGATIVE_INFINITY;
      const flipped: Flipped[] = [];
      let last: number | undefined;
      for (const record of records) {
        if (record.counter <= through) continue;
        if (asked.cut !== undefined && Log.order(Lines.key(row, record.counter), asked.cut) > 0)
          break;
        applied += 1;
        last = record.counter;
        this.#taken.push({ writer: row.writer, counter: record.counter });
        changed = true;
        if (record.retracted === true || Own.replaced(field, row)) continue;
        const ops = Records.folded(record);
        let flip: Flip | undefined;
        if (refused !== undefined) flip = refused;
        else if (row.seed !== undefined && row.seed !== field.control.seed) flip = "seed";
        else if (field.raw) flip = "raw";
        else {
          await field.need(ops, own);
          const judged: Judged = await field.judge(ops, own);
          if (judged.held) flip = "held";
          else if (judged.bytes > bound) flip = "bound";
          else {
            const rank = rooms?.get(record.counter);
            const refused = await field.apply(ops, own, judged, rank);
            if (refused !== undefined) flip = "limit";
            else
              this.#landed.push({
                writer: row.writer,
                index: own,
                counter: record.counter,
                ops,
                ...(rank === undefined ? {} : { rank }),
              });
          }
        }
        if (flip !== undefined && refused === undefined) Folder.#refuse(flip);
        if (flip !== undefined) flipped.push({ counter: record.counter, code: FLIPS[flip] });
      }
      await this.#mark(row, flipped);
      const whole = last === undefined || last >= decoded.last;
      if (whole && last !== undefined) {
        await this.store.delete("chunkRows", row._id);
        cursor = cursorPast(row);
      } else if (last !== undefined) {
        cursor = { ...cursorPast(row), seq: row.seq - 1, through: last };
        await this.store.patch("chunkRows", row._id, { through: last });
        more = true;
        break;
      } else {
        more = true;
        break;
      }
    }
    let row = from;
    if (!more && own.length > 0 && !(await this.store.narrowed(asked.table, asked.rowId))) {
      const past =
        asked.moved !== true
          ? []
          : from === asked.value
            ? born
              ? []
              : chain.map((adoption) => ({
                  index: adoption.index,
                  ops: Folder.#ordered(field.kind, adoption.edits),
                }))
            : await this.#past(field, asked.value, given);
      for (const owned of own) await this.#own(field, owned, given, bound);
      for (const { index, ops } of past) {
        if (ops.length === 0) continue;
        await field.need(ops, index);
        if ((await field.apply(ops, index, await field.judge(ops, index))) !== undefined)
          throw new EmbeddedInvariantError("chunked: an adoption's ops refused again");
      }
      if (past.length > 0 && from !== asked.value) row = asked.value;
      changed = true;
      this.#held = true;
    }
    const outside = !sameVersion(asked.entry, control.row);
    if (!changed && !outside) {
      if (stored === null) {
        await this.store.insert("chunkHeads", control);
        await bodies.flush();
      }
      return { kind: "idle" };
    }
    const value = await field.value(row);
    const folded = await field.finish(counter);
    const version: Version = { counter, nonce: this.store.nonce() };
    const handed = field.digest(asked.value);
    const digested = field.digest(value);
    const named = !outside && digested === laid;
    const shown = outside || (digested !== handed && !named);
    const entered = shown || stored !== null;
    const placed = field.state;
    await this.#write(field, folded, placed.head !== undefined, bodies, counter);
    const state = bodies.state(placed.encode(), control.parts);
    const folds = new Folds(this.store);
    const followed =
      stored !== null && chain.length === 0 && !field.raw && field.next === control.next;
    const kept = followed
      ? await folds.write(
          asked.field,
          { from: control.version, version, next: control.next, digest: control.digest },
          this.#landed,
          { kept: control.kept ?? 0, bytes: field.bytes },
        )
      : control.kept;
    const patch = {
      version,
      ...(entered ? { row: version } : {}),
      digest: named ? handed : digested,
      state: state.state,
      parts: state.parts,
      raw: field.raw ? (true as const) : undefined,
      next: field.next,
      writers: given.n,
      bytes: field.bytes,
      cursor,
      ...(first === undefined
        ? {}
        : {
            seed: field.control.seed,
            seeded: field.control.seeded,
            adopted: field.control.adopted,
          }),
      kept,
    };
    const id =
      stored === null
        ? await this.store.insert("chunkHeads", { ...control, ...patch })
        : stored._id;
    if (stored !== null) await this.store.patch("chunkHeads", id, patch);
    await bodies.flush();
    this.#wrote = { control: { ...control, ...patch, _id: id }, handed };
    return {
      kind: "folded",
      value,
      version,
      shown,
      entered,
      records: applied,
      flipped: this.#flips,
      more,
    };
  }

  /** {@link Hold} */
  async #past(
    field: Field,
    value: Value,
    given: Given,
  ): Promise<{ readonly index: number; readonly ops: Edited[] }[]> {
    const late = field.chain.length;
    await field.adopted(value, given.n);
    const out = [];
    for (const adoption of field.chain.slice(late)) {
      if ((await this.#index(field, adoption.writer.hex, given, true)) !== adoption.index)
        throw new EmbeddedInvariantError("chunked: an adoption's index given apart");
      out.push({ index: adoption.index, ops: Folder.#ordered(field.kind, adoption.edits) });
    }
    return out;
  }

  /** {@link Hold}: a row of the push this fold runs in, applied after the slice, the cursor left
   * at the slice's end. A record the fold would flip throws, so the push logs its call's rows for
   * the settle, which flips it with its marker. */
  async #own(field: Field, row: Owned, given: Given, bound: number): Promise<void> {
    if (Own.replaced(field, row) || (row.seed !== undefined && row.seed !== field.control.seed))
      throw new ConvexError({ embeddedRekey: true });
    if (field.raw) throw new ConvexError({ code: FLIPS.raw });
    const records = Records.decode(row.records, row.writer).records;
    const own = await this.#index(field, row.writer, given);
    const rooms = await this.#rooms(row.writer, records);
    for (const record of records) {
      this.#taken.push({ writer: row.writer, counter: record.counter });
      if (record.retracted === true) continue;
      const ops = Records.folded(record);
      await field.need(ops, own);
      const judged = await field.judge(ops, own);
      if (judged.held) throw new ConvexError({ code: FLIPS.held });
      if (judged.bytes > bound) throw new ConvexError({ code: FLIPS.bound });
      const rank = rooms?.get(record.counter);
      const refused = await field.apply(ops, own, judged, rank);
      if (refused !== undefined) throw new ConvexError({ code: FLIPS.limit });
      this.#landed.push({
        writer: row.writer,
        index: own,
        counter: record.counter,
        ops,
        ...(rank === undefined ? {} : { rank }),
      });
    }
  }

  /** {@link Ranked}: on a room row, the rank each of `records` of `writer`'s a room frame made
   * folds at; a record none made folds unranked. */
  async #rooms(
    writer: string,
    records: readonly Logged[],
  ): Promise<ReadonlyMap<number, Rank> | undefined> {
    if (this.rooms === undefined || records.length === 0) return undefined;
    return await this.rooms.order.ranks(
      writer,
      records.map(({ counter }) => counter),
      this.rooms.room,
    );
  }

  /** Whether every op of `row` folds to one state whatever rows fold before or after it. A row
   * holding another folds after every row committed before it ({@link Last}): its slice reads
   * the log past the snapshot, so a row a concurrent push commits there conflicts this one. */
  static #commutes(this: void, kind: Kind, row: Owned): boolean {
    return Records.decode(row.records, row.writer).records.every((record) =>
      Records.folded(record).every((edited) =>
        edited.ops.every((op) => Folder.#commuting(kind, op)),
      ),
    );
  }

  /** {@link Hold} */
  static #ordered(this: void, kind: Kind, edits: readonly Edited[]): Edited[] {
    return edits
      .map((edited) => ({
        ...edited,
        ops: edited.ops.filter((op) => !Folder.#commuting(kind, op)),
      }))
      .filter((edited) => edited.ops.length > 0);
  }

  /** Whether `op` of a field of `kind` folds to one state whatever rows fold before or after it:
   * a text's insert or delete, an item or node put or dropped, and a count field's difference. A
   * move, a hang, an item's set, a mark and every other keyed op leave what the last folded wrote,
   * a difference under a map's key included, which an unset of the key takes. */
  static #commuting(this: void, kind: Kind, op: Op): boolean {
    switch (op.kind) {
      case "insert":
      case "delete":
      case "put":
      case "drop":
      case "nest":
        return true;
      case "keyed":
        return kind.kind === "count" && op.edit.kind === "count";
      case "ahead":
        return Folder.#commuting(kind, op.op);
      case "mark":
      case "move":
      case "set":
      case "hang":
        return false;
    }
  }

  /** {@link Settled}, {@link Isolated}: a record a fold would flip, thrown with the flip's code, so
   * the fold of every field of its row rolls back, the settle narrows to the record and flips it in
   * every field it wrote at once (fields/merge.yaml, Cut). */
  static #refuse(this: void, flip: Flip): never {
    throw new ConvexError({ code: FLIPS[flip], embeddedFlip: true });
  }

  /** {@link Settled}: the flip a row's settle names by `code`, the one its narrowed fold threw; a
   * code no flip carries is a settle that handed one it never threw, an invariant. */
  static flip(this: void, code: string | undefined): Flip | undefined {
    if (code === undefined) return undefined;
    const flips: readonly Flip[] = ["held", "seed", "bound", "limit", "raw", "invariant"];
    const flip = flips.find((each) => FLIPS[each] === code);
    if (flip === undefined) throw new EmbeddedInvariantError(`chunked: a settle flips by ${code}`);
    return flip;
  }

  /** {@link Settled}: the code a fold's flip threw, none for any other failure. */
  static flipped(this: void, error: unknown): string | undefined {
    if (!(error instanceof ConvexError) || typeof error.data !== "object" || error.data === null)
      return undefined;
    const code: unknown = Reflect.get(error.data, "code");
    return Reflect.get(error.data, "embeddedFlip") === true && typeof code === "string"
      ? code
      : undefined;
  }

  /** The documents and maps a fold wrote: the root's head chunk into the control's state when
   * `inline`, its document then deleted where it had one, and otherwise into its own document, as
   * every other chunk, index chunk and keyed chunk goes into its own document's parts
   * ({@link Parted}); a chunk a re-key replaced is deleted, its map kept at `counter`, the
   * control's next version ({@link Repointed}). */
  async #write(
    field: Field,
    written: readonly Written[],
    inline: boolean,
    bodies: Bodies,
    counter: number,
  ): Promise<void> {
    const head = field.router.first;
    const name = field.field;
    let wrote = false;
    for (const { address, folded, applied, container } of written) {
      for (const chunk of folded.chunks) {
        const headed = address.length === 0 && chunk.inc === head;
        if (headed && inline) continue;
        bodies.write(chunk.inc, container.bytes(chunk.inc));
        wrote ||= headed;
      }
      for (const ids of folded.ids) bodies.write(ids.number, container.bytes(ids.number));
      for (const slots of folded.slots) bodies.write(slots.number, container.bytes(slots.number));
      for (const values of applied.written)
        bodies.write(values.number, container.bytes(values.number));
      for (const number of applied.dropped) bodies.delete(number);
      for (const map of folded.maps) {
        const out = new Bytes();
        map.write(out);
        await this.store.insert("chunkMaps", {
          field: name,
          inc: map.inc,
          version: counter,
          map: stored(out.finish()),
        });
        bodies.delete(map.inc);
      }
    }
    if (head === undefined) return;
    if (inline && field.inlined !== head) bodies.delete(head);
    else if (!inline && !wrote && field.inlined === head) {
      const root = field.parts[0]?.container;
      if (root !== undefined) bodies.write(head, root.bytes(head));
    }
    field.inlined = inline ? head : undefined;
  }
}
