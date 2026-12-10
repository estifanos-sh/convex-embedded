/**
 * A push call's fields held as chunks (hybrid H): each field's `S`, read once a call on a stale
 * snapshot at its first record, and moved by each record of the call in turn. A
 * record is prepared before its handler runs (its reads answer `render(S)`, its declared argument
 * is `render(S + edit)`, its ops admitted), judged once it ran (applied when it wrote
 * `render(S + ops)`, retracted when it kept what it read, replaced by the deployment's correction
 * otherwise), and the call's rows are logged once at its end, one row a field, each with the wake
 * of its settle.
 */
import type { Value } from "convex/values";
import type { FunctionArgs, GenericDataModel, GenericMutationCtx } from "convex/server";

import { Addressed } from "../component/chunked/addressed";
import { Lineage } from "../component/sequenced/lineage";
import {
  Admit,
  type Cause,
  type Event,
  type Fielded,
  type Prep,
  type Stepped,
  type Wrote as Left,
} from "../component/chunked/admit";
import type { Kept } from "../component/chunked/applied";
import type { Further } from "../component/chunked/further";
import type { Doc } from "../component/server";
import { Folds as Chunked } from "../component/chunked/folds";
import { Head } from "../component/chunked/head";
import { Judged } from "../component/sequenced/judged";
import { Log, type Entry } from "../component/chunked/log";
import { Meter } from "../component/meter";
import { type Logged, Records, writerTie } from "../component/chunked/records";
import { type Snap, Snapshot } from "../component/chunked/snapshot";
import { FIRST, type Pair, type Version, digest } from "../component/chunked/version";
import type { Edited } from "../sequence/chunk/fold";
import { Row } from "../sequence/chunk/op";
import { Values } from "../sequence/values";
import type { Kind } from "../sequence/schema";
import { hostedError, inadmissible } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { Limit, type Usage } from "../lib/limit";
import type { Bare, HeldVerdicts, Refused } from "../component/sequenced/answers";
import { compare } from "../lib/compare";
import type { HeldAnswer, HeldCall, HeldField, Pushed, Stood, Wrote } from "./batch";
import type { Landed } from "./batch";
import { type Checked, Folds, type Place, type Stored } from "./folds";
import { Settles, type Wake, valueOf } from "./settles";
import { HeldKind } from "./held";
import { Transport } from "./transport";
import { Unminted } from "./unminted";
import { Respelled as Names } from "./respelled";
import { Paged } from "./paged";
import type { EmbeddedComponent } from "./define";
import type { Installation } from "./installation";
import type {
  Adopted,
  Applied,
  Behind,
  Born,
  Faithful,
  Hold,
  Hosted as HostedLaw,
  Inserted,
  Prepared as Carried,
  Reads,
  Removed,
  Unlanded,
  Woken,
} from "../../../../docs/spec/fields/log.yaml";
import type { Cut, Holds, Turn, Verdicts } from "../../../../docs/spec/fields/merge.yaml";
import type { Resent } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Respelled } from "../../../../docs/spec/fields/lineage.yaml";
import type { Commands } from "../../../../docs/spec/fields/kinds.yaml";
import type { Seated as SeatedLaw } from "../../../../docs/spec/mutations/nested.yaml";
import type { Runs as RunsLaw } from "../../../../docs/spec/mutations/replay.yaml";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";
import type {
  Replay,
  Viewed as ViewedLaw,
} from "../../../../docs/spec/runtime/limits/transactions.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;

/** What a record's handler runs with for one held field it names: each value at most once, and
 * only where the handler reads it ({@link Carried}). */
export interface Prepared {
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  /** `render(S)`: what a read of the field answers; none where that is the row's value as the
   * call's check read it on the call's own snapshot, which the handler reads from its row. */
  readonly read?: Value;
  /** The argument the handler takes as its declared whole value, `expected`. */
  readonly argument?: string;
  /** `render(S + ops)`, the write that applies the record as authored: only as `argument`, or
   * what a record that wrote the kind's empty value left. */
  readonly expected?: Value;
  /** `expected`'s digest, by which the record's judge compares what the handler wrote. */
  readonly digest: string;
  /** The digest of `expected` with the items the record added written new, which the judge takes
   * as `expected` too ({@link Unminted}); none where it added none. */
  readonly unminted?: string;
  /** {@link Respelled}: `expected`'s digest with each id the call found spelled hosted, where that
   * is not {@link digest}. */
  readonly spelled?: string;
  /** `expected` is not `read`, so a handler that writes none of the field leaves it apart. */
  readonly moved?: true;
  /** The counter of the call's record before it on the field, whose `expected` `read` is: a run
   * holding both hands this one none ({@link RunsLaw}). */
  readonly after?: number;
  /** `read` is what the run's record `after` names left, handed it once. */
  readonly left?: true;
  /** The field's row is one a record of the call inserts, so it is bare and its row holds what
   * the handler leaves of it ({@link Born}, {@link Inserted}). */
  readonly born?: true;
  /** The digest of what the field's row holds, where the call knows it ({@link SeatedLaw}). */
  readonly row?: string;
  /** The record wrote the kind's empty value, a removal among them: its handler's removal of the
   * field or write of that value is `expected` itself ({@link Removed}). */
  readonly emptied?: true;
}

/** A record prepared, or refused: the call answers the refusal ({@link Heads.reject}) or, for a
 * record prepared ahead of its run, drops it ({@link Heads.drop}). */
export type Preparation =
  | { readonly kind: "ready"; readonly held: readonly Prepared[] }
  | { readonly kind: "refused" };

/** A field's state across the call. */
interface Held {
  readonly place: Place;
  readonly kind: Kind;
  readonly checked: {
    readonly value: Value;
    readonly entry?: Version;
    readonly snap: Snap;
    readonly bytes: number;
  };
  /** `checked.value` is the row's value as the call's check read it on the call's own snapshot. */
  readonly stored?: true;
  head: Head;
  /** `head`'s render, from the last admit until a rebuild moves it. */
  shown?: Value;
  readonly started: boolean;
  /** The digest of what the field's row holds as the call's records left it, which a field born
   * in the call answers ({@link Born}). */
  row: string;
  /** {@link SeatedLaw}: the digest of what the row holds, where the call knows it. */
  physical?: string;
  /** {@link SeatedLaw}: a run's seat of the field the call's hold stores over, `checked.value`
   * standing for what the row held before it; with the row as that run left it, until a later run
   * writes the row. */
  seat?: {
    readonly digest: string;
    row?: { readonly rest: number; readonly entries?: Value; readonly bytes: number };
  };
  /** Each with `record`, the counter of the call's record that logged it: a field's records count
   * in the held store, a receipt by the call's ({@link Resent}). */
  readonly logged: (Logged & { readonly record: number })[];
  /** The last value of the field digested, and its digest: a value is hashed once while it stands. */
  digested?: { readonly value: Value; readonly digest: string };
  /** Records prepared and not judged yet, in the call's order, each with what it was prepared;
   * `unkeyed`, one whose ops were dropped, keyed on a seed the field moved off ({@link Unlanded}). */
  readonly pending: {
    /** Its counter among the field's records in the held store. */
    readonly counter: number;
    /** The counter of the call's record, which a run and a receipt name it by. */
    readonly record: number;
    readonly ops: readonly Edited[];
    readonly prepared: Prepared;
    /** `render(S + ops)` as it was prepared. */
    readonly expected: Value;
    readonly unkeyed?: true;
  }[];
  /** `applied`: `S` holds every op of `pending`, `ahead` the last of them that did not run, which
   * the call prepares again from what each was prepared while the records before it are the call's
   * records before it; `unapplied` ({@link Respelled}): `S` holds none of `pending`'s ops, a
   * correction of the record before them having moved it: each is admitted again at its own judge,
   * so a run of respelled records costs each what it touches. */
  stage: { kind: "applied"; ahead: number } | { kind: "unapplied" };
  pair?: Pair;
  /** `S` as it stood when the call had logged `logged` of its records and held none pending, which
   * a rebuild stands on in place of every record before them ({@link Applied}): none once an
   * outside write's adoption moved `S`. */
  base?: { readonly kept: Pick<Kept, "docs" | "bytes">; readonly logged: number };
  /** Opened for the records that do not name it before any record named it: the first that does
   * opens it again where the call's records wrote its row since. */
  eager?: true;
  /** Its read moved since the run's records were last handed it. */
  moved: boolean;
  /** The counter of the call's first record that named it, so every record after it reads it as
   * `S`, whatever its rows; a record before it, run again once its run ended before records it
   * prepared, reads it as it read it then. */
  named?: number;
  /** The run whose table last took its read: none, or an earlier run, where the table holds none. */
  handed?: number;
  /** The run whose table took its read for every record past one whose device read its row
   * ({@link Carried}). */
  wide?: number;
}

/** A field's `S` as the call's view read it: on the call's own snapshot where `current`. */
type Viewed = Checked["fields"][number] & { readonly current: boolean };

/** A row a record of the call names, by its hosted id and by the id its device names it by. */
export interface Written {
  readonly table: string;
  readonly rowId: string;
  readonly lineage: string;
}

const stored = (bytes: Uint8Array): ArrayBuffer => new Uint8Array(bytes).buffer;

/** A row of the call's log. */
type Line = Entry["rows"][number];

/** What a field's judge takes its run to have left: what it wrote, the value a correction takes it
 * to, and whether that value names the rows the call found by their hosted ids ({@link Respelled}). */
interface Taken {
  readonly wrote: Left;
  readonly next: Value | undefined;
  readonly respelled: boolean;
}

export class Heads {
  readonly #fields = new Map<string, Held>();
  /** Each record's rows of a field, decoded once, by field and record counter. */
  readonly #edits = new Map<string, Edited[]>();
  /** Every record's rows of a field as its check reads them, one encoding a record. */
  readonly #ops = new Map<string, ArrayBuffer[]>();
  readonly #verdicts: { counter: number; held: HeldAnswer[] }[] = [];
  #viewed: Map<string, Viewed> | undefined;
  #trusted: { logged: number | null; stamp: string } | undefined;
  #refused = false;
  /** Each refused record's cause, as its receipt names it. */
  readonly #causes = new Map<number, string>();
  /** Each record's admission, by its counter. */
  readonly #admits = new Map<number, Admit>();
  /** Each row's held fields the call reads, by row. */
  readonly #rows = new Map<string, Set<string>>();
  /** The run the records are handed in, one more each time a run begins. */
  #run = 0;
  /** The fields a record of the call named, and those of them moved since they were handed. */
  readonly #named = new Set<Held>();
  readonly #dirty = new Set<Held>();
  /** Each table holding a field a record of the call named, with the least counter that named
   * one there. */
  readonly #tables = new Map<string, number>();
  /** Every held field the call's records name is open, so a record that does not name it reads
   * its `S`. */
  #opened = false;
  /** {@link ViewedLaw}: the held fields the call's check left unread in its transaction, and their
   * rows, which a record naming ends the call at its boundary. */
  readonly #unviewed = { fields: new Set<string>(), rows: new Set<string>() };
  /** Each chunk's parts a further read answered, by field, control version and chunk. */
  readonly #furthered = new Map<string, readonly Doc<"chunkBodies">[]>();

  /** `places`: every held field the call's records carry; `held`: each record's entries; `born`:
   * each row a record the call runs inserts, by table and hosted id. */
  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    private readonly call: HeldCall,
    private readonly places: readonly Place[],
    held: readonly (readonly HeldField[])[],
    private readonly born: ReadonlySet<string> = new Set(),
  ) {
    const own = writerTie(call.writer);
    for (const entries of held)
      for (const entry of entries) {
        const edits = entry.rows.map(({ address, row }) => ({
          address,
          ops: Row.decode(new Uint8Array(row), Row.OWN, own).ops,
        }));
        this.#edits.set(Heads.#key(entry.field, entry.counter), edits);
        const ops = this.#ops.get(entry.field) ?? [];
        ops.push(stored(Addressed.encode(edits, own)));
        this.#ops.set(entry.field, ops);
      }
  }

  /** {@link Behind}, {@link Carried}: the held fields the call's check reads, every held field of
   * each row its records name, one its records name as they name it and any other as its device
   * names it (`Lineage.ref`). */
  static places(
    this: void,
    kinds: ReadonlyMap<string, ReadonlyMap<string, Kind>>,
    named: readonly Place[],
    rows: readonly Written[],
  ): Place[] {
    const out = new Map<string, Place>();
    for (const place of named) {
      const key = Heads.#at(place.table, place.rowId, place.name);
      if (!out.has(key)) out.set(key, place);
    }
    for (const { table, rowId, lineage } of new Map(
      rows.map((row) => [`${row.table}\u0000${row.rowId}`, row] as const),
    ).values())
      for (const [name, kind] of kinds.get(table) ?? []) {
        const key = Heads.#at(table, rowId, name);
        if (HeldKind.decode(kind) !== undefined && !out.has(key))
          out.set(key, { field: Lineage.ref(table, lineage, name), table, rowId, name });
      }
    return [...out.values()];
  }

  static #at(this: void, table: string, rowId: string, name: string): string {
    return `${table}\u0000${rowId}\u0000${name}`;
  }

  /** `holding` as the call holds it, and its read to be handed again. */
  #hold(holding: Held): void {
    const { table, rowId, field } = holding.place;
    this.#fields.set(field, holding);
    const key = `${table}\u0000${rowId}`;
    const fields = this.#rows.get(key) ?? new Set<string>();
    fields.add(field);
    this.#rows.set(key, fields);
    this.#move(holding);
  }

  /** `holding`'s read moved: handed again to the next record of its rows, and to every next
   * record once a record named it. */
  #move(holding: Held): void {
    holding.moved = true;
    if (holding.named !== undefined) this.#dirty.add(holding);
  }

  static #key(this: void, field: string, counter: number): string {
    return `${field}\u0000${counter}`;
  }

  /** {@link Behind}: a chunk read past the check, read once a call. The stale snapshot and the
   * control's version fix its parts, so every head the call opens or rebuilds on the field at that
   * version is handed the call's read of it. */
  readonly #further: Further = {
    bodies: async (field, incs, version) => {
      const key = (inc: number): string =>
        `${field}\u0000${version.counter}\u0000${version.nonce}\u0000${inc}`;
      const unread = incs.filter((inc) => !this.#furthered.has(key(inc)));
      if (unread.length > 0) {
        const docs = await this.ctx.runQuery(
          Folds.FURTHER,
          { field, incs: unread, version },
          { useStaleSnapshot: true },
        );
        if (docs === null) return undefined;
        const parts = new Map<number, Doc<"chunkBodies">[]>(unread.map((inc) => [inc, []]));
        for (const doc of docs) parts.get(doc.inc)?.push(doc);
        for (const [inc, held] of parts) this.#furthered.set(key(inc), held);
      }
      return incs.flatMap((inc) => this.#furthered.get(key(inc)) ?? []);
    },
  };

  /** {@link Born}: a field of a row a record of the call inserts, whose row the call's
   * transaction writes, is bare: the row holds what the call's records' handlers left, their
   * judge's `S` (one a record replaced holds what its handler wrote, its items' `_id`s minted at the
   * start), and the field keeps no document, reads and writes nothing of the row, logs and wakes
   * nothing, its first later write starting it from the row's value; the push answers it unstarted
   * with that value's digest. */
  #bare(place: Place, holds: (place: Place) => boolean): boolean {
    return this.#born(place) && holds(place);
  }

  /** Whether `place`'s row is one a record of the call inserts. */
  #born(place: Place): boolean {
    return this.born.has(`${place.table}\u0000${place.rowId}`);
  }

  /** {@link Behind}: every field's `S` in one read on a stale snapshot, trusted when it is at or
   * past the writer's last answered call the device names, if it names one, the call's log then
   * reading the writer's admission again, and read again in the transaction for each field whose
   * stale `S` does not know every chunk the call's rows name, and each unstarted there that the
   * call's records write, an unstarted field beside them standing on a stale snapshot that is the
   * transaction's own; every field read in the transaction
   * where none is trusted, and for a call sent again whole. The rows are read on the stale snapshot
   * alone where it is the transaction's own, so a check in the transaction reads `S` and no row
   * ({@link Replay}). A field of a row a record of the call
   * inserts is read nowhere: it holds no document and its row no value before the call
   * ({@link Born}), so the check reads only the writer's documents for it, in the transaction where
   * no other field's read is trusted. `first`, the reading record's fields and rows: a check in the
   * transaction of any other field holds `reserve` back ({@link ViewedLaw}). */
  async #view(
    first?: {
      readonly named: ReadonlySet<string>;
      readonly rows: ReadonlySet<string>;
      readonly reserve?: Partial<Usage>;
    },
    reserve: Partial<Usage> = {},
  ): Promise<Map<string, Viewed>> {
    if (this.#viewed !== undefined) return this.#viewed;
    const asking = (places: readonly Place[], unstarted: ReadonlySet<string> = new Set()) => ({
      writer: this.call.writer,
      whole: this.call.whole,
      fields: places.map((place) => ({
        ...place,
        ops: this.#ops.get(place.field) ?? [],
        ...(unstarted.has(place.field) ? { unstarted: true } : {}),
      })),
    });
    const viewed = new Map<string, Viewed>();
    const now = this.ctx.meta.getSnapshotTs();
    let writer: Snap | undefined;
    const take = (places: readonly Place[], checked: Checked): void => {
      writer = checked.writer;
      for (const [at, { field }] of places.entries()) {
        const each = checked.fields[at];
        if (each !== undefined)
          viewed.set(field, {
            ...each,
            snap: Snapshot.join(each.snap, checked.writer),
            current: checked.at === now,
          });
      }
    };
    const read = this.places.filter((place) => !this.#born(place));
    const index = new Map(read.map((place, at) => [place, at] as const));
    const opened = (place: Place): boolean =>
      first === undefined ||
      first.named.has(place.field) ||
      first.rows.has(`${place.table}\u0000${place.rowId}`);
    /** {@link ViewedLaw}: `places` checked in the transaction, `rows` each one's row where the stale
     * snapshot read it: those of the reading record's fields and rows whole, the rest only while
     * the transaction holds `reserve` back, each past the first it could not read left unviewed. */
    const transacted = async (
      places: readonly Place[],
      unstarted?: ReadonlySet<string>,
      rows?: readonly (Stored | undefined)[],
    ): Promise<{ readonly place: Place; readonly at: number; readonly checked: Checked }[]> => {
      const split = places.map((place, at) => ({ place, row: rows?.[at] }));
      const own = split.filter(({ place }) => opened(place));
      const rest = split.filter(({ place }) => !opened(place));
      const rowsOf = (part: typeof split) =>
        rows === undefined ? undefined : part.map(({ row }) => row);
      const out: { place: Place; at: number; checked: Checked }[] = [];
      if (own.length > 0 || writer === undefined) {
        const mine = own.map(({ place }) => place);
        const checked =
          first?.reserve === undefined
            ? await Folds.check(
                this.ctx,
                this.installation,
                asking(mine, unstarted),
                false,
                rowsOf(own),
              )
            : await Folds.check(
                this.ctx,
                this.installation,
                asking(mine, unstarted),
                false,
                rowsOf(own),
                first.reserve,
              );
        if (checked === undefined || checked.fields.length < mine.length)
          throw inadmissible("limitExceeded", Limit.text("databaseQueries"));
        take(mine, checked);
        out.push(...mine.map((place, at) => ({ place, at, checked })));
      }
      if (rest.length === 0) return out;
      const theirs = rest.map(({ place }) => place);
      const checked = await Folds.check(
        this.ctx,
        this.installation,
        asking(theirs, unstarted),
        false,
        rowsOf(rest),
        reserve,
      );
      const answered = checked?.fields.length ?? 0;
      if (checked !== undefined) {
        take(theirs.slice(0, answered), checked);
        out.push(...theirs.slice(0, answered).map((place, at) => ({ place, at, checked })));
      }
      for (const place of theirs.slice(answered)) {
        viewed.delete(place.field);
        this.#unviewed.fields.add(place.field);
        this.#unviewed.rows.add(`${place.table}\u0000${place.rowId}`);
      }
      return out;
    };
    const stored = (checked: Checked, places: readonly Place[]): Stored[] | undefined =>
      checked.at !== now
        ? undefined
        : places.map((place) => {
            const field = checked.fields[index.get(place) ?? -1];
            if (field === undefined)
              throw hostedError("EMBEDDED_INVARIANT", "a call's view answered fewer fields");
            const { value, digest: hashed, entry, bytes } = field;
            return { value, digest: hashed, ...(entry === undefined ? {} : { entry }), bytes };
          });
    if (this.call.whole || read.length === 0)
      await transacted(
        read,
        undefined,
        read.length === 0 ? undefined : await Folds.stored(this.ctx, this.installation, read),
      );
    else {
      const stale = await Folds.check(this.ctx, this.installation, asking(read), true);
      const behind = read.filter((_, at) => stale.fields[at]?.snap.behind === true);
      const before = new Map(read.map((place, at) => [place.field, stale.fields[at]] as const));
      const unstarted = new Set(
        behind.flatMap(({ field }) => (before.get(field)?.snap.heads.length === 0 ? [field] : [])),
      );
      const { after } = this.call;
      if (
        (stale.fields.length > behind.length || unstarted.size > 0) &&
        (after === undefined || stale.at >= after)
      ) {
        this.#trusted = {
          logged: (await new Snapshot(stale.writer).admission(this.call.writer))?.logged ?? null,
          stamp: stale.stamp,
        };
        take(read, stale);
        const writes = behind.filter(
          ({ field }) => !unstarted.has(field) || this.#ops.has(field) || stale.at !== now,
        );
        if (writes.length > 0)
          for (const { place, at, checked: again } of await transacted(
            writes,
            unstarted,
            stored(stale, writes),
          )) {
            const { field } = place;
            const stood = before.get(field)?.snap;
            const read = again.fields[at];
            const each = viewed.get(field);
            if (stood === undefined || read === undefined || each === undefined) continue;
            if (unstarted.has(field) && read.snap.heads.length === 0)
              viewed.set(field, {
                ...each,
                snap: Snapshot.join(Snapshot.again(stood, read.snap), again.writer),
              });
          }
      } else await transacted(read, undefined, stored(stale, read));
    }
    for (const place of this.places) {
      const kind = this.installation.kinds.get(place.table)?.get(place.name);
      if (writer === undefined || kind === undefined || !this.#born(place)) continue;
      const value = valueOf(null, place.name, kind);
      viewed.set(place.field, {
        value,
        digest: digest(value),
        snap: Snapshot.join(Snapshot.born(place.field, this.call.writer, now), writer),
        bytes: 0,
        current: true,
      });
    }
    this.#viewed = viewed;
    return viewed;
  }

  async #open(
    held: Place,
    kind: Kind,
    value: (place: Place) => Promise<Value | undefined>,
  ): Promise<Held> {
    const place = { field: held.field, table: held.table, rowId: held.rowId, name: held.name };
    const viewed = await this.#view();
    const written = await value(place);
    const checked =
      written !== undefined && !this.#born(place)
        ? await this.#recheck(place, viewed, written)
        : viewed.get(held.field);
    if (checked === undefined) throw hostedError("EMBEDDED_INVARIANT", "a held field unviewed");
    const at = written ?? checked.value;
    const hashed = written === undefined ? checked.digest : digest(written);
    const asked = {
      field: held.field,
      kind,
      writer: this.call.writer,
      digest: hashed,
      ops: this.#ops.get(held.field) ?? [],
      ...(this.#born(place) ? { born: true } : {}),
    };
    const head = await Head.open(checked.snap, asked, kind, at, this.#further);
    return {
      place,
      kind,
      checked: {
        value: at,
        snap: checked.snap,
        bytes: checked.bytes,
        ...(checked.entry === undefined ? {} : { entry: checked.entry }),
      },
      ...(written === undefined && checked.current ? { stored: true as const } : {}),
      ...(written !== undefined || checked.current ? { physical: hashed } : {}),
      head,
      started: checked.snap.heads.length > 0,
      row: hashed,
      digested: { value: at, digest: hashed },
      logged: [],
      pending: [],
      stage: { kind: "applied", ahead: 0 },
      moved: true,
    };
  }

  /** `field` let go where the call holds none of its records, only records prepared ahead that did
   * not run, and an earlier record of the call wrote its row past what `S` stands on: that record's
   * hosted write ({@link HostedLaw}) is below every later record of the call ({@link Cut}), so the
   * first of them opens the field again on what the write left. */
  async #outrun(field: string, value: (place: Place) => Promise<Value | undefined>): Promise<void> {
    const holding = this.#fields.get(field);
    if (
      holding === undefined ||
      holding.logged.length > 0 ||
      holding.pending.length !== Heads.#ahead(holding)
    )
      return;
    const now = await value(holding.place);
    if (now === undefined || digest(now) === digest(holding.checked.value)) return;
    this.#fields.delete(field);
    this.#named.delete(holding);
    this.#dirty.delete(holding);
  }

  /** The field as the call's transaction holds it, where an earlier record of the call wrote its row
   * past what the call's check read: a hosted write in the push folds the field in the transaction
   * ({@link HostedLaw}), so the check's `S` stands before that fold, and a record after it stands on
   * the fold's state ({@link Cut}), never adopting the call's own write as an outside one. */
  async #recheck(
    place: Place,
    viewed: Map<string, Viewed>,
    written: Value,
  ): Promise<Viewed | undefined> {
    const checked = viewed.get(place.field);
    if (checked === undefined || digest(written) === checked.digest) return checked;
    const again = await Folds.check(this.ctx, this.installation, {
      writer: this.call.writer,
      whole: this.call.whole,
      fields: [{ ...place, ops: this.#ops.get(place.field) ?? [] }],
    });
    const field = again?.fields[0];
    if (again === undefined || field === undefined)
      throw inadmissible("limitExceeded", Limit.text("databaseQueries"));
    const now = {
      ...field,
      snap: Snapshot.join(field.snap, again.writer),
      current: again.at === this.ctx.meta.getSnapshotTs(),
    };
    viewed.set(place.field, now);
    return now;
  }

  /** `S` again from the call's snapshot with the records the call logged so far, then those of
   * `kept`: a record that did not run left its ops in `S`. A base the call kept stands for every
   * record logged before it, so a rebuild applies only the records since. */
  async #rebuild(holding: Held, kept: Held["pending"] = []): Promise<void> {
    const head = await this.#reopened(holding);
    for (const { ops } of kept) await Heads.#applied(head, ops);
    holding.head = head;
    holding.shown = undefined;
    holding.pending.splice(0, holding.pending.length, ...kept);
    holding.stage = { kind: "applied" as const, ahead: 0 };
    this.#move(holding);
  }

  /** {@link Patch}, {@link Faithful} */
  async #faithful(
    holding: Held,
    ops: readonly Edited[],
    written: Value,
    spelling: Names,
  ): Promise<boolean> {
    const parts = await Folds.kept(
      this.ctx,
      this.installation,
      holding.place.field,
      holding.pair?.control ?? FIRST,
    );
    const undone = parts === undefined ? undefined : Chunked.undone(parts, this.call.writer);
    if (undone === undefined) return false;
    const head = await this.#reopened(holding);
    if ((await Heads.#applied(head, ops)) !== undefined) return false;
    for (const { index, edits } of undone)
      if ((await Heads.#applied(head, edits, index)) !== undefined) return false;
    return Values.equal(spelling.written(await head.render()), written);
  }

  async #reopened(holding: Held): Promise<Head> {
    const { checked, place, kind, base } = holding;
    const head = await Head.open(
      checked.snap,
      {
        field: place.field,
        kind,
        writer: this.call.writer,
        digest: Heads.#digest(holding, checked.value),
        ops: [],
        ...(this.#born(place) ? { born: true } : {}),
      },
      kind,
      checked.value,
      this.#further,
      base?.kept,
    );
    head.carry(holding.head.counter);
    for (const logged of holding.logged.slice(base?.logged ?? 0))
      await Heads.#applied(head, Records.folded(logged));
    return head;
  }

  static async #applied(
    this: void,
    head: Head,
    ops: readonly Edited[],
    own = head.own,
  ): Promise<Error | undefined> {
    await head.field.need(ops, own);
    return await head.field.apply(ops, own, await head.field.judge(ops, own));
  }

  /** `S` with the ops of every record {@link Held.stage} unapplied left pending, where the call reads it
   * past its judges. */
  async #restore(holding: Held): Promise<void> {
    if (holding.stage.kind === "applied") return;
    holding.stage = { kind: "applied" as const, ahead: 0 };
    const { head } = holding;
    for (const { ops } of holding.pending) {
      await head.field.need(ops, head.own);
      await head.field.apply(ops, head.own, await head.field.judge(ops, head.own));
    }
    holding.shown = undefined;
    this.#move(holding);
  }

  /** {@link Respelled}: a record of the run past an earlier record's correction, its ops admitted
   * again on `S` as that correction left it. Refused there, `S` stands without them and the field
   * is refused with that check's code, as preparing refuses it; where `S + ops` renders, its ids
   * spelled hosted, other than it was prepared, a write that left it as prepared is corrected to
   * that as the run handed it, its ids spelled hosted, and the records after it in its run stand
   * past that correction as they ran past its write. A restore's write is its ops, which apply as
   * authored on `S` as the correction left it, never corrected ({@link Patch}). */
  async #again(
    holding: Held,
    prepared: Held["pending"][number],
    judged: Taken,
    spelling: Names,
    restored: boolean,
  ): Promise<Taken | { readonly refused: string }> {
    const { ops, expected } = prepared;
    if (judged.wrote === "kept") return judged;
    const refused = Admit.refusal(await holding.head.admit(ops));
    if (refused !== undefined) {
      const later = [...holding.pending];
      await this.#rebuild(holding);
      holding.pending.push(...later);
      holding.stage = { kind: "unapplied" };
      return { refused };
    }
    holding.shown = undefined;
    if (judged.wrote === "other" || restored) return judged;
    const rendered = await holding.head.render();
    if (Values.equal(spelling.written(rendered), spelling.written(expected))) return judged;
    if (judged.wrote === "none" && prepared.prepared.unminted !== undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a record written new moved past its correction");
    return {
      wrote: "other",
      next: judged.next ?? spelling.written(expected),
      respelled: true,
    };
  }

  /** {@link Respelled}: the records after a respelled one that ran in its run, a prefix of
   * `pending`, which stand past its correction as they ran past it ({@link RunsLaw}). */
  static #ran(this: void, pending: Held["pending"], ran: ReadonlySet<number>): Held["pending"] {
    const end = pending.findIndex(({ record }) => !ran.has(record));
    return end === -1 ? [...pending] : pending.slice(0, end);
  }

  /** `S` without the records prepared ahead that did not run. */
  async #behind(holding: Held): Promise<void> {
    const ahead = Heads.#ahead(holding);
    if (ahead > 0)
      await this.#rebuild(holding, holding.pending.slice(0, holding.pending.length - ahead));
  }

  /** What `record` was prepared ahead, where every held field it names stands at it. */
  #stands(record: Pushed): Prepared[] | undefined {
    const out: Prepared[] = [];
    for (const held of record.held ?? []) {
      const holding = this.#fields.get(held.field);
      const next =
        holding === undefined || Heads.#ahead(holding) === 0
          ? undefined
          : holding.pending[holding.pending.length - Heads.#ahead(holding)];
      if (next?.counter !== held.counter) return undefined;
      out.push(next.prepared);
    }
    return out;
  }

  /** `record`'s fields past what it was prepared ahead. */
  #reuse(record: Pushed): void {
    for (const held of record.held ?? []) {
      const holding = this.#fields.get(held.field);
      if (holding === undefined) continue;
      if (holding.stage.kind === "applied")
        holding.stage = { kind: "applied", ahead: holding.stage.ahead - 1 };
      this.#move(holding);
      holding.pair = held.pair;
    }
  }

  /** `record`'s admission stepped by `event`, kept for its next. */
  #step(record: Pushed, event: Event): Stepped {
    const stepped = (this.#admits.get(record.counter) ?? new Admit()).step(event);
    this.#admits.set(record.counter, new Admit(stepped.state));
    return stepped;
  }

  static #commands(this: void, record: Pushed, edits: Map<string, Edited[]>): number {
    let commands = 0;
    for (const held of record.held ?? [])
      for (const edited of edits.get(Heads.#key(held.field, held.counter)) ?? [])
        commands += edited.ops.length;
    return commands;
  }

  /** `render(S)`, kept until `S` moves. */
  static async #render(this: void, holding: Held): Promise<Value> {
    holding.shown ??= await holding.head.render();
    return holding.shown;
  }

  /** `value`'s digest, hashed only where it is not the value `holding` last digested. */
  static #digest(this: void, holding: Held, value: Value): string {
    if (holding.digested?.value !== value) holding.digested = { value, digest: digest(value) };
    return holding.digested.digest;
  }

  /** {@link Carried}: a read that is the row's value as the call's check read it on the call's own
   * snapshot, which the record reads from its row. */
  static #stored(this: void, holding: Held, read: Value): boolean {
    return (
      holding.stored === true &&
      holding.physical === Heads.#digest(holding, holding.checked.value) &&
      Values.equal(read, holding.checked.value)
    );
  }

  /** What the next record reads of a field it does not name, none where its row holds it: `S`, or
   * while records prepared ahead did not run, `S` as the first of them was prepared on. */
  static #ahead(this: void, holding: Held): number {
    return holding.stage.kind === "applied" ? holding.stage.ahead : 0;
  }

  static async #read(this: void, holding: Held): Promise<Value | undefined> {
    const ahead = Heads.#ahead(holding);
    if (ahead > 0) return holding.pending[holding.pending.length - ahead]?.prepared.read;
    const read = await Heads.#render(holding);
    return Heads.#stored(holding, read) ? undefined : read;
  }

  /** {@link Carried}: what the next record reads of each held field it does not name of `rows`, the
   * rows it names, and of each field a record of the call named, whatever its row: the head on the
   * push's snapshot as the call's records before it left it, the same `S` a record naming it
   * reads; any other field it reads as stored. `whole` where a run begins, its table holding none:
   * each such field whose read is not its row's value; otherwise each field its table does not hold
   * yet, and each moved since the table took it, one with no read back at its row's value, a field
   * a record named marked `named` for every later record. `counter` is the reading record's: a
   * field only records after it named, prepared ahead in a run that ended before them, is not
   * named for it. The call opens every held field it reads once, at its first record. `need`, for
   * a record replayed alone ({@link Reads}): of the fields named before it, only those of `need`'s
   * rows, the rows its device's run read, never one a field named before it on every row. `read`,
   * the rows its device's run read: each field of them the call holds that the run's table took or
   * `unfolded` names, the fields holding the device's records no fold folded, reads as `S`, the
   * writer's rows an earlier call logged and no fold folded included, for this record and every
   * later one of its run, as Convex's queued mutations each read what the ones before wrote.
   * `reserve`, what the reading record holds back past its handler, which the call's check of the
   * fields of the records after it leaves the transaction, and `checked`, what it holds back past
   * the check of its own, which that check leaves ({@link ViewedLaw}). */
  async reads(
    counter: number,
    named: ReadonlySet<string>,
    whole: boolean,
    rows: ReadonlySet<string>,
    value: (place: Place) => Promise<Value | undefined>,
    need?: ReadonlySet<string>,
    read: ReadonlySet<string> = new Set(),
    unfolded: ReadonlySet<string> = new Set(),
    reserve: Partial<Usage> = {},
    checked?: Partial<Usage>,
  ): Promise<Stood[]> {
    if (!this.#opened && this.places.length > 0) {
      this.#opened = true;
      const viewed = await this.#view(
        {
          named,
          rows: new Set([...rows, ...read, ...(need ?? [])]),
          ...(checked === undefined ? {} : { reserve: checked }),
        },
        reserve,
      );
      for (const place of this.places) {
        const kind = HeldKind.decode(this.installation.kinds.get(place.table)?.get(place.name));
        if (kind === undefined || !viewed.has(place.field) || this.#fields.has(place.field))
          continue;
        const holding = await this.#open(place, kind, value);
        holding.eager = true;
        this.#hold(holding);
      }
    }
    if (whole) this.#run += 1;
    const out: Stood[] = [];
    const seen = new Set<Held>();
    const before = (holding: Held): boolean =>
      holding.named !== undefined && holding.named < counter;
    const hand = async (holding: Held | undefined): Promise<void> => {
      if (holding === undefined || seen.has(holding)) return;
      seen.add(holding);
      const fresh = holding.handed !== this.#run;
      if (named.has(holding.place.field) || !(fresh || holding.moved)) return;
      holding.moved = false;
      holding.handed = this.#run;
      this.#dirty.delete(holding);
      const read = await Heads.#read(holding);
      if (fresh && read === undefined) return;
      const { table, rowId, name } = holding.place;
      out.push({
        table,
        rowId,
        name,
        ...(read === undefined ? {} : { read }),
        ...(before(holding) ? { named: true as const } : {}),
      });
    };
    for (const row of read)
      for (const field of this.#rows.get(row) ?? []) {
        const holding = this.#fields.get(field);
        if (holding === undefined || seen.has(holding) || named.has(field)) continue;
        const fresh = holding.handed !== this.#run;
        if (fresh && !unfolded.has(field)) continue;
        seen.add(holding);
        if (holding.wide === this.#run && !(fresh || holding.moved)) continue;
        const stood = await Heads.#read(holding);
        if (fresh && stood === undefined) continue;
        holding.moved = false;
        holding.handed = this.#run;
        holding.wide = this.#run;
        this.#dirty.delete(holding);
        const { table, rowId, name } = holding.place;
        out.push({
          table,
          rowId,
          name,
          ...(stood === undefined ? {} : { read: stood }),
          named: true,
        });
      }
    for (const row of rows)
      for (const field of this.#rows.get(row) ?? []) await hand(this.#fields.get(field));
    if (need !== undefined) {
      for (const row of need)
        for (const field of this.#rows.get(row) ?? []) {
          const holding = this.#fields.get(field);
          if (holding !== undefined && before(holding)) await hand(holding);
        }
      return out;
    }
    for (const holding of whole ? [...this.#named] : [...this.#dirty])
      if (before(holding)) await hand(holding);
    return out;
  }

  /** {@link ViewedLaw}: whether a record naming `named` and the rows `rows` names a held field the
   * call's check left unread, so it ends the call at its boundary. */
  unviewed(named: ReadonlySet<string>, rows: ReadonlySet<string>): boolean {
    for (const field of named) if (this.#unviewed.fields.has(field)) return true;
    for (const row of rows) if (this.#unviewed.rows.has(row)) return true;
    return false;
  }

  /** A held field as the call holds it, which the push's meter predicts its hold by: its value, `S`
   * rendered past the records the call prepared, else its row's as the call's check read it; and
   * whether the check read it started. None for a field the call has not opened. */
  /** {@link ViewedLaw}: whether the call's check ran, at the first record that read its fields. */
  get opened(): boolean {
    return this.#opened;
  }

  /** {@link Replay}: what the call's hold reads at most of the rows of the fields its records
   * logged so far ({@link Folds.reads}). */
  get hold(): number {
    return Folds.reads(
      [...this.#fields.values()].flatMap(({ logged, place, seat, checked }) =>
        logged.length === 0
          ? []
          : [{ place, ...(seat === undefined ? {} : { seat }), bytes: checked.bytes }],
      ),
    );
  }

  held(
    field: string,
  ): { readonly value: Value; readonly started: boolean; readonly bytes: number } | undefined {
    const holding = this.#fields.get(field);
    return holding === undefined
      ? undefined
      : {
          value: holding.shown ?? holding.checked.value,
          started: holding.started,
          bytes: holding.checked.bytes,
        };
  }

  /** {@link Cut}: the held fields the call's records logged so far, which its hold folds only at
   * its end: a later record's run writing one through the hosted path would stand below them. */
  get logs(): string[] {
    return [...this.#fields.values()].flatMap(({ logged, place }) =>
      logged.length === 0 ? [] : [Lineage.ref(place.table, place.rowId, place.name)],
    );
  }

  /** {@link Reads}: the tables holding a field a record of the call before `counter` named, the
   * ones a record replayed alone reads outside its rows only by a miss. */
  withheld(counter: number): string[] {
    return [...this.#tables].flatMap(([table, least]) => (least < counter ? [table] : []));
  }

  /** A record before its handler runs. `value`: a row's field as the call's earlier records left
   * it, for a row the call inserted; a record past {@link Commands} is refused. {@link Unlanded} */
  async prepare(
    record: Pushed,
    value: (place: Place) => Promise<Value | undefined>,
    hosted: (id: string) => string | undefined,
  ): Promise<Preparation> {
    const spelling = new Names(hosted);
    for (const held of record.held ?? []) await this.#outrun(held.field, value);
    const again =
      record.held === undefined || record.held.length === 0 ? undefined : this.#stands(record);
    const prep: Prep =
      again !== undefined
        ? "again"
        : Heads.#commands(record, this.#edits) > LIMITS.recordCommands
          ? "over"
          : "fresh";
    const touched: Held[] = [];
    const stepped = this.#step(record, { kind: "prepare", prep });
    const prepared = await this.#prepared(record, stepped, touched);
    if (prepared !== undefined) return prepared;
    switch (stepped.state.kind) {
      case "prepared":
        if (again !== undefined) return { kind: "ready", held: again };
        throw hostedError("EMBEDDED_INVARIANT", "a held record prepared again unprepared");
      case "preparation":
        break;
      default:
        throw hostedError("EMBEDDED_INVARIANT", `a held record prepared ${stepped.state.kind}`);
    }
    const out: Prepared[] = [];
    const pending: [Held, Held["pending"][number]][] = [];
    for (const held of record.held ?? []) {
      const kind = HeldKind.decode(this.installation.kinds.get(held.table)?.get(held.name));
      const edits = this.#edits.get(Heads.#key(held.field, held.counter));
      if (kind === undefined || edits === undefined) {
        const unheld = this.#step(record, { kind: "field", fielded: { kind: "unheld" } });
        return await this.#done(record, unheld, touched);
      }
      let holding = this.#fields.get(held.field);
      const handed = holding?.handed;
      if (holding?.eager === true) {
        delete holding.eager;
        if ((await value(holding.place)) !== undefined) holding = undefined;
      }
      if (holding === undefined) {
        holding = await this.#open(held, kind, value);
        if (handed !== undefined) holding.handed = handed;
        this.#hold(holding);
      }
      if (holding.named === undefined || record.counter < holding.named) {
        holding.named = record.counter;
        this.#named.add(holding);
        this.#move(holding);
        const least = this.#tables.get(held.table);
        if (least === undefined || record.counter < least)
          this.#tables.set(held.table, record.counter);
      }
      if (holding.head.restored(held.pair, holding.checked.entry)) {
        const restored = this.#step(record, { kind: "field", fielded: { kind: "restored" } });
        return await this.#done(record, restored, touched);
      }
      if (holding.pending.length === 0) Heads.#base(holding);
      const before = holding.pending.at(-1);
      const read = await Heads.#render(holding);
      touched.push(holding);
      const fielded: Fielded = holding.head.moved(held.pair)
        ? { kind: "moved" }
        : {
            kind: "checked",
            check: await holding.head.admit(edits),
            view: this.#trusted === undefined ? "current" : "stale",
          };
      const checked = this.#step(record, { kind: "field", fielded });
      const ended = await this.#prepared(record, checked, touched, holding);
      if (ended !== undefined) return ended;
      const unkeyed = checked.effects.some((effect) => effect.kind === "unkeyed");
      const expected = await holding.head.render();
      const unminted = new Unminted(kind, read).written(expected);
      const spelled = spelling.written(expected);
      holding.shown = expected;
      this.#move(holding);
      if (held.edit !== undefined)
        throw hostedError("EMBEDDED_INVARIANT", "a declared argument's edit apart from its row");
      holding.pair = held.pair;
      const values = {
        table: held.table,
        rowId: held.rowId,
        name: held.name,
        ...(Heads.#stored(holding, read) ? {} : { read }),
        ...(held.argument === undefined ? {} : { argument: held.argument, expected }),
        digest: digest(expected),
        ...(unminted === undefined ? {} : { unminted: digest(unminted) }),
        ...(spelled === expected ? {} : { spelled: digest(spelled) }),
        ...(Values.equal(read, expected) ? {} : { moved: true as const }),
        ...(before !== undefined && before.expected === read ? { after: before.record } : {}),
        ...(this.#born(holding.place)
          ? { born: true as const }
          : holding.physical === undefined
            ? {}
            : { row: holding.physical }),
        ...(held.emptied === true ? { expected, emptied: true as const } : {}),
      };
      pending.push([
        holding,
        unkeyed
          ? {
              counter: held.counter,
              record: record.counter,
              ops: [],
              prepared: values,
              expected,
              unkeyed,
            }
          : {
              counter: held.counter,
              record: record.counter,
              ops: edits,
              prepared: values,
              expected,
            },
      ]);
      out.push(values);
    }
    const ready = this.#step(record, { kind: "ready" });
    for (const effect of ready.effects)
      if (effect.kind === "ready")
        for (const [holding, values] of pending) holding.pending.push(values);
    return { kind: "ready", held: out };
  }

  /** A preparing step's effects performed: none when the record goes on preparing. */
  async #prepared(
    record: Pushed,
    stepped: Stepped,
    touched: readonly Held[],
    holding?: Held,
  ): Promise<Preparation | undefined> {
    let ended: Preparation | undefined;
    for (const effect of stepped.effects)
      switch (effect.kind) {
        case "behind":
          for (const held of record.held ?? []) {
            const each = this.#fields.get(held.field);
            if (each !== undefined) await this.#behind(each);
          }
          break;
        case "reuse":
          this.#reuse(record);
          break;
        case "refuse":
          ended = await this.#refuse(
            record,
            touched,
            effect.code,
            this.#cause(effect.cause, holding),
          );
          break;
        case "pend":
        case "unkeyed":
          break;
        default:
          throw hostedError("EMBEDDED_INVARIANT", `a held record prepared to ${effect.kind}`);
      }
    return ended;
  }

  /** A preparing step that ends the record's preparation, performed. */
  async #done(record: Pushed, stepped: Stepped, touched: readonly Held[]): Promise<Preparation> {
    const ended = await this.#prepared(record, stepped, touched);
    if (ended === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a held field refused unrefused");
    return ended;
  }

  /** Which check a refusal names, as the receipt's reason does. */
  #cause(cause: Cause, holding: Held | undefined): string {
    switch (cause.kind) {
      case "commands":
      case "unheld":
      case "restored":
        return cause.kind;
      case "admit": {
        const reason = holding?.head.reason(cause.check) ?? cause.check.kind;
        return `admit: ${reason}, ${cause.view} view`;
      }
      default:
        return cause;
    }
  }

  /** {@link Held.base}: `S` kept where the call holds no record pending. */
  static #base(this: void, holding: Held): void {
    const field = holding.head.field;
    holding.base = field.adopting
      ? undefined
      : { kept: { docs: field.moved, bytes: field.bytes }, logged: holding.logged.length };
  }

  async #refuse(
    record: Pushed,
    touched: readonly Held[],
    code: string,
    cause: string,
  ): Promise<Preparation> {
    Transport.why("held", "refused", record.counter, code, cause);
    this.#refused = true;
    this.#causes.set(record.counter, cause);
    for (const holding of new Set(touched)) await this.#rebuild(holding, [...holding.pending]);
    return { kind: "refused" };
  }

  /** The receipt of a record refused for a held field's code, its reason naming the check that
   * refused it, and each held field's answer. */
  reject(record: Pushed): { readonly error: Refused; readonly held: readonly HeldAnswer[] } {
    for (const effect of this.#step(record, { kind: "reject" }).effects)
      switch (effect.kind) {
        case "reject": {
          const cause = this.#causes.get(record.counter) ?? effect.cause.kind;
          return {
            error: {
              code: "EMBEDDED_REJECTED",
              reason: `a held field refused ${effect.code} (${cause})`,
            },
            held: (record.held ?? []).map(() => ({ verdict: "refused", code: effect.code })),
          };
        }
        default:
          break;
      }
    throw hostedError("EMBEDDED_INVARIANT", "a held record rejected unrefused");
  }

  /** A refusal of a record prepared ahead of its run: it is prepared again in its turn. */
  drop(record: Pushed): void {
    this.#step(record, { kind: "drop" });
  }

  /** Whether `error` is a judge's unread throw, which ends the call rolled back whole. */
  static unread(this: void, error: unknown): boolean {
    return Folds.unread(error);
  }

  /** Records prepared that did not run (a handler threw, or a run ended before them): `S` keeps
   * their ops for the call's next records, which are they in its order, and stands without them
   * once a record the call prepares or judges is not. */
  async unrun(): Promise<void> {
    for (const holding of this.#fields.values()) {
      await this.#restore(holding);
      holding.stage = { kind: "applied", ahead: holding.pending.length };
      this.#move(holding);
    }
    for (const [counter, admit] of this.#admits)
      this.#admits.set(counter, new Admit(admit.step({ kind: "unrun" }).state));
  }

  /** The record ran and left `written` of each held field it names where that is not the record's
   * `expected`: applied; retracted where it kept what it read, `S` standing as the record found it
   * and its answer `replaced` with no correction ({@link Carried}); or replaced and the call goes on
   * ({@link Turn}). A handler that wrote `render(S + ops)` as it was handed hosted ids, `hosted`
   * naming the rows the call found by them, applies, its correction naming them so
   * ({@link Respelled}). A field whose ops were dropped is never applied: a handler that left it
   * kept what it read ({@link Unlanded}). A record past an earlier record's correction in its run
   * whose ops `S` refuses again is refused with that check's code, as preparing refuses it, and the
   * records after it in its run stand past it as they ran past it ({@link Respelled}). A field a
   * restore wrote last faithfully applies as authored, past an earlier record's correction too, and
   * is never corrected to what the restore wrote; one not faithful is a Head ({@link Patch}). A correction whose chunks no snapshot at
   * `S`'s control version answered rolls the call back whole, for the device to send it again
   * reading every chunk. Answers the
   * verdicts up to the last one not applied ({@link Verdicts}), which the call's log keeps on the
   * record's receipt. */
  async judge(
    record: Pushed,
    written: (place: Place) => Wrote | undefined,
    hosted: (id: string) => string | undefined,
    ran: ReadonlySet<number> = new Set(),
  ): Promise<HeldAnswer[]> {
    const spelling = new Names(hosted);
    if (this.#step(record, { kind: "ran" }).state.kind !== "trial")
      throw hostedError("EMBEDDED_INVARIANT", "a held record judged unprepared");
    const answers: HeldAnswer[] = [];
    for (const held of record.held ?? []) {
      const holding = this.#fields.get(held.field);
      if (holding === undefined) throw hostedError("EMBEDDED_INVARIANT", "a held field unprepared");
      if (holding.pending.length <= Heads.#ahead(holding))
        throw hostedError(
          "EMBEDDED_INVARIANT",
          "a held record judged before it was prepared again",
        );
      const prepared = holding.pending.shift();
      if (prepared?.counter !== held.counter)
        throw hostedError("EMBEDDED_INVARIANT", "a held record judged out of its order");
      const left = written(holding.place);
      const rewritten =
        left?.respelled === undefined ? undefined : spelling.written(prepared.expected);
      if (rewritten !== undefined && digest(rewritten) !== left?.respelled)
        throw hostedError("EMBEDDED_INVARIANT", "a respelled write the call spells otherwise");
      if (left?.seat !== undefined) {
        const { digest: seated, ...row } = left.seat;
        holding.physical = seated;
        holding.seat = {
          digest: seated,
          row: { rest: row.rest, entries: row.entries, bytes: row.bytes },
        };
      } else if (left?.seated === true) holding.physical = undefined;
      if (left?.written !== undefined) holding.row = digest(left.written);
      else if (left?.respelled !== undefined) holding.row = left.respelled;
      else if (left !== undefined && left.unwritten !== true)
        holding.row =
          (left.unminted === true ? prepared.prepared.unminted : undefined) ??
          prepared.prepared.digest;
      else if (left?.seated === true && prepared.prepared.read !== undefined)
        holding.row = digest(prepared.prepared.read);
      if (held.stamp !== undefined && !(Number.isSafeInteger(held.stamp) && held.stamp > 0))
        throw inadmissible("limitExceeded", "a frame stamped past 2^53 - 1");
      const stamped =
        held.stamp === undefined
          ? {}
          : {
              stamp: held.stamp,
              ...(record.chain === undefined ? {} : { chain: new Uint8Array(record.chain) }),
            };
      const restored =
        left?.restored === true &&
        left.written !== undefined &&
        (await this.#faithful(holding, prepared.ops, left.written, spelling));
      const spelled =
        !restored &&
        (rewritten !== undefined ||
          (left?.written !== undefined &&
            Values.equal(spelling.written(prepared.expected), left.written)));
      const each = Heads.#left(left, spelled, restored);
      const found: Taken = {
        wrote: prepared.unkeyed ? Admit.unkeyed(each) : each,
        next: restored ? undefined : (left?.written ?? rewritten),
        respelled: spelled,
      };
      const judged =
        holding.stage.kind === "applied"
          ? found
          : await this.#again(holding, prepared, found, spelling, restored);
      const { ops } = prepared;
      const { next, respelled } =
        "refused" in judged ? { next: undefined, respelled: false } : judged;
      const effects = [
        ...this.#step(
          record,
          "refused" in judged
            ? { kind: "again", code: judged.refused }
            : { kind: "wrote", wrote: judged.wrote },
        ).effects,
      ];
      let minted: Edited[] | undefined;
      let kept: Held["pending"] = [];
      while (effects.length > 0) {
        const effect = effects.shift();
        switch (effect?.kind) {
          case "log":
            if (typeof effect.verdict === "object") {
              holding.logged.push({
                record: record.counter,
                counter: held.counter,
                ops: [],
                retracted: true,
                ...stamped,
              });
              kept = Heads.#ran(holding.pending, ran);
              holding.pending.splice(0);
              holding.stage = { kind: "applied" as const, ahead: 0 };
              answers.push({ verdict: "refused", code: effect.verdict.refused });
              break;
            }
            switch (effect.verdict) {
              case "applied":
                holding.logged.push({
                  record: record.counter,
                  counter: held.counter,
                  ops,
                  ...(minted === undefined ? {} : { correction: minted }),
                  ...stamped,
                });
                answers.push({ verdict: "applied" });
                break;
              case "retracted":
                holding.logged.push({
                  record: record.counter,
                  counter: held.counter,
                  ops,
                  retracted: true,
                  ...stamped,
                });
                if (holding.stage.kind === "applied") await this.#rebuild(holding);
                else {
                  kept = Heads.#ran(holding.pending, ran);
                  holding.stage = { kind: "applied" as const, ahead: 0 };
                  holding.pending.splice(0);
                  holding.shown = undefined;
                  this.#move(holding);
                }
                answers.push({ verdict: "replaced" });
                break;
              case "replaced":
                if (minted === undefined)
                  throw hostedError("EMBEDDED_INVARIANT", "a held record replaced uncorrected");
                holding.logged.push({
                  record: record.counter,
                  counter: held.counter,
                  ops,
                  correction: minted,
                  ...stamped,
                });
                answers.push({
                  verdict: "replaced",
                  correction: stored(Addressed.encode(minted, writerTie(this.call.writer))),
                });
                break;
              default:
                return effect.verdict;
            }
            break;
          case "correct": {
            if (holding.stage.kind === "unapplied") {
              kept = Heads.#ran(holding.pending, ran);
              holding.stage = { kind: "applied" as const, ahead: 0 };
              holding.pending.splice(0);
            } else if (holding.pending.length > 0) {
              kept = respelled ? Heads.#ran(holding.pending, ran) : [];
              await this.#rebuild(holding);
              if ((await holding.head.admit(ops)).kind !== "taken")
                throw hostedError(
                  "EMBEDDED_INVARIANT",
                  "a held record admitted once refused again",
                );
            }
            holding.shown = undefined;
            if (next === undefined)
              throw hostedError("EMBEDDED_INVARIANT", "a held record corrected unwritten");
            minted = respelled
              ? await holding.head.respell(spelling.beside(await holding.head.render()), next)
              : await holding.head.correct(next);
            this.#move(holding);
            effects.push(...this.#step(record, { kind: "corrected" }).effects);
            break;
          }
          default:
            throw hostedError("EMBEDDED_INVARIANT", `a held record judged to ${effect?.kind}`);
        }
      }
      if (kept.length > 0) {
        holding.pending.splice(0, holding.pending.length, ...kept);
        holding.stage = { kind: "unapplied" };
        holding.shown = undefined;
        this.#move(holding);
      } else if (holding.pending.length === 0)
        holding.stage = { kind: "applied" as const, ahead: 0 };
    }
    let verdicts: HeldAnswer[] = [];
    for (const effect of this.#step(record, { kind: "answer" }).effects)
      if (effect.kind === "answer") verdicts = answers.slice(0, effect.verdicts.length);
    if (verdicts.length > 0) this.#verdicts.push({ counter: record.counter, held: verdicts });
    return verdicts;
  }

  /** {@link SeatedLaw}: a run wrote `rows` past the seats it answered (`answered`, by table, row
   * and name): the call no longer knows what they hold. */
  written(rows: readonly { table: string; rowId: string }[], answered: ReadonlySet<string>): void {
    for (const { table, rowId } of rows)
      for (const field of this.#rows.get(`${table}\u0000${rowId}`) ?? []) {
        const holding = this.#fields.get(field);
        if (holding === undefined) continue;
        if (answered.has(Heads.#at(table, rowId, holding.place.name))) continue;
        holding.physical = undefined;
        if (holding.seat !== undefined) delete holding.seat.row;
      }
  }

  /** {@link Carried}: what the handler left of a field, as its judge takes it. */
  static #left(this: void, left: Wrote | undefined, respelled: boolean, restored: boolean): Left {
    if (left?.kept === true) return "kept";
    if (restored) return "none";
    if (left?.written === undefined && left?.respelled === undefined) return "none";
    return respelled ? "respelled" : "other";
  }

  /** The call's rows, one a field it logged, and the markers its fence made durable. A field whose
   * row the call's transaction writes (`holds`) folds in it first ({@link Hold}), its rows
   * applied there and never logged, and answers each its check read unstarted as it stays bare, on
   * the call's own snapshot, but no field's chunks: a device lands those by its chunks read, at the
   * transition that read answers, with the rest of the row ({@link Holds}); the log writes the
   * rest, each naming the call's one wake of their rows ({@link Woken}), and counts the held fields' records as logged
   * ({@link Behind}). A call that trusted its view and refused a held record logs with no row, so
   * its view is checked again. A row whose view adopted an outside write names the control version
   * it stood on and how many of the window's adoptions, and carries the one its view derived past
   * the window's log, which the hold or the log writes ({@link Adopted}). The hold writes what the
   * log writes whatever it folds, and leaves the transaction room for the log's rows of the fields
   * it does not hold, each as the log writes it, and `after`, what the call writes past its log,
   * or logs every field it would have held; a log past a limit then refuses the call typed
   * ({@link Replay}). */
  async log(
    holds: (place: Place) => boolean,
    identity?: string,
    after: Partial<Usage> = {},
  ): Promise<Landed[]> {
    const logged: { holding: Held; last: number; row: Omit<Line, "wake"> }[] = [];
    let deployed: number | undefined;
    for (const holding of this.#fields.values()) {
      await this.#restore(holding);
      const last = holding.logged[holding.logged.length - 1];
      const first = holding.logged[0];
      if (last === undefined || first === undefined) continue;
      deployed = Math.max(deployed ?? 0, holding.head.counter);
      const kept =
        holding.pending.length === 0 && !holds(holding.place) ? holding.head.kept : undefined;
      const row = this.#line(holding, holding.logged, identity, kept);
      logged.push({ holding, last: last.counter, row });
    }
    const handed = new Set(
      logged.flatMap(({ holding }) =>
        holds(holding.place) && !this.#bare(holding.place, holds) ? [holding] : [],
      ),
    );
    for (const holding of this.#fields.values())
      if (holding.seat !== undefined && !handed.has(holding))
        await Folds.unseat(this.ctx, holding.place, {
          base: holding.checked.value,
          digest: holding.seat.digest,
          ...(holding.seat.row === undefined ? {} : { row: holding.seat.row }),
        });
    if (
      logged.length === 0 &&
      this.call.forget.length === 0 &&
      !(this.#refused && this.#trusted !== undefined)
    )
      return [];
    const bare = logged.filter(({ holding }) => this.#bare(holding.place, holds));
    const { writer } = this.call;
    const unhanded = logged.filter(({ holding }) => !handed.has(holding));
    let last: number | undefined;
    for (const { holding, last: counter } of logged)
      if (handed.has(holding)) last = Math.max(last ?? counter, counter);
    const verdicts = Paged.encode(this.#kept(bare.map(({ holding }) => holding)));
    const folded = await Folds.hold(
      this.ctx,
      this.installation,
      logged.flatMap(({ holding, row }) =>
        handed.has(holding) ? [this.#holds(holding, row)] : [],
      ),
      {
        writer,
        rows: Paged.encode(
          unhanded.map(({ row: { field, rowId, last: counter, stood, level, adoption } }) => ({
            field,
            rowId,
            last: counter,
            ...(stood === undefined ? {} : { stood }),
            ...(level === undefined ? {} : { level }),
            ...(adoption === undefined ? {} : { adoption }),
          })),
        ),
        forget: Paged.encode(this.call.forget),
        ...(deployed === undefined ? {} : { deployed }),
        ...(last === undefined ? {} : { held: last }),
        ...(this.#trusted === undefined ? {} : { trusted: this.#trusted }),
        verdicts,
      },
      {
        bytes: unhanded.reduce(
          (bytes, { row }) => bytes + Log.bytes(writer, row),
          after.bytesWritten ?? 0,
        ),
        documents: unhanded.length + (after.documentsWritten ?? 0),
      },
    );
    const held = new Set([...folded.held, ...bare.map(({ holding }) => holding.place.field)]);
    const landed: Landed[] = bare.map(({ holding }) => ({
      field: holding.place.field,
      chunks: {
        kind: "unstarted" as const,
        row: { digest: holding.row },
        own: holding.head.own,
      },
    }));
    const left = logged.filter(({ holding }) => !held.has(holding.place.field));
    const woken = new Map<string, Wake>();
    for (const { holding } of left) {
      const { table, rowId } = holding.place;
      const key = `${table}\u0000${rowId}`;
      woken.set(key, { table, rowId });
    }
    const wake = await new Settles(this.ctx.scheduler).rows([...woken.values()]);
    const rows = left.map(({ row }) => {
      if (wake === undefined) throw hostedError("EMBEDDED_INVARIANT", "a logged field unwoken");
      return { ...row, wake };
    });
    let through: number | undefined;
    for (const { holding, last } of logged)
      if (held.has(holding.place.field)) through = Math.max(through ?? last, last);
    if (folded.marked && rows.length === 0) return landed;
    await this.ctx
      .runMutation(
        this.installation.component.chunks.log,
        folded.marked
          ? { writer, rows: Paged.encode(rows), forget: [], marked: true }
          : {
              writer,
              rows: Paged.encode(rows),
              forget: Paged.encode(this.call.forget),
              ...(deployed === undefined ? {} : { deployed }),
              ...(through === undefined ? {} : { held: through }),
              ...(this.#trusted === undefined ? {} : { trusted: this.#trusted }),
              verdicts,
            },
      )
      .catch(async (error: unknown) => {
        throw (await new Meter(this.ctx).refuse(error)) ?? error;
      });
    return landed;
  }

  /** The log's row of `holding`'s `logged` records. */
  #line(
    holding: Held,
    logged: Held["logged"],
    identity: string | undefined,
    kept?: Held["head"]["kept"],
  ): Omit<Line, "wake"> {
    const { field } = holding.head;
    const fresh = holding.started ? field.fresh : undefined;
    const level = field.chain.length;
    return {
      field: holding.place.field,
      rowId: holding.place.rowId,
      name: holding.place.name,
      records: stored(new Records(logged).encode(this.call.writer)),
      last: logged[logged.length - 1]?.counter ?? 0,
      seq: (logged[0]?.record ?? 0) + 1,
      ...(identity === undefined ? {} : { principal: identity }),
      ...(holding.pair === undefined ? {} : { pair: holding.pair }),
      ...(holding.started ? {} : { seed: Heads.#digest(holding, holding.checked.value) }),
      ...(kept === undefined ? {} : { kept }),
      ...(holding.started && field.adopting
        ? { stood: field.control.version.counter, ...(level > 1 ? { level } : {}) }
        : {}),
      ...(fresh === undefined
        ? {}
        : {
            adoption: {
              index: fresh.index,
              writer: fresh.writer.hex,
              digest: fresh.digest,
              value: fresh.value,
            },
          }),
    };
  }

  /** `holding` as {@link Folds.hold} folds it, its own records `row`'s. */
  #holds(holding: Held, row: Omit<Line, "wake">) {
    const { place, kind, seat } = holding;
    const { records, seed, principal, stood, level, adoption } = row;
    return {
      place,
      kind,
      ...(seat === undefined
        ? {}
        : {
            seat: {
              base: holding.checked.value,
              digest: seat.digest,
              ...(seat.row === undefined ? {} : { row: seat.row }),
            },
          }),
      own: {
        writer: this.call.writer,
        records,
        ...(seed === undefined ? {} : { seed }),
        ...(principal === undefined ? {} : { principal }),
      },
      ...(stood === undefined ? {} : { stood }),
      ...(level === undefined ? {} : { level }),
      ...(adoption === undefined ? {} : { adoption }),
      ...(holding.started ? {} : { unstarted: true as const }),
      ...(holding.started && holding.head.indexed !== undefined
        ? { named: { writer: this.call.writer, ...holding.head.indexed } }
        : {}),
      read: holding.checked.value,
      logged: Log.bytes(this.call.writer, row),
    };
  }

  /** {@link Hold}, {@link Deferred}: the trial of the hold of `rows`, the rows of a run's records
   * prepared and not yet run that the call tries: every held field of each row with the call's
   * records of it and the run's own as authored, each field keeping, at `k`, those of the run's
   * first `k + 1` records, for the run to try with the records it commits; none where no field of
   * them stands. A row the call's records insert is bare and holds nothing ({@link Born}). */
  async trial(
    records: readonly Pushed[],
    rows: ReadonlySet<string>,
    identity?: string,
  ): Promise<FunctionArgs<EmbeddedComponent["chunks"]["hold"]> | undefined> {
    const run = new Map(records.map((record, at) => [record.counter, { record, at }] as const));
    const fields = [];
    for (const holding of this.#fields.values()) {
      const { place } = holding;
      if (!rows.has(`${place.table}\u0000${place.rowId}`) || this.#born(place)) continue;
      const kept = Array.from({ length: records.length }, () => 0);
      const own = holding.pending.flatMap(({ record: pushed, counter, ops }) => {
        const ran = run.get(pushed);
        if (ran === undefined) return [];
        const { record } = ran;
        for (let k = ran.at; k < kept.length; k += 1) kept[k] = (kept[k] ?? 0) + 1;
        const stamp = record.held?.find(({ field }) => field === place.field)?.stamp;
        return [
          {
            record: pushed,
            counter,
            ops,
            ...(stamp === undefined
              ? {}
              : {
                  stamp,
                  ...(record.chain === undefined ? {} : { chain: new Uint8Array(record.chain) }),
                }),
          },
        ];
      });
      const logged = [...holding.logged, ...own];
      if (logged.length === 0) continue;
      fields.push({
        ...this.#holds(holding, this.#line(holding, logged, identity)),
        cuts: kept.map((count) => holding.logged.length + count),
      });
    }
    return fields.length === 0
      ? undefined
      : await Folds.trial(this.ctx, this.installation, fields, this.call.writer);
  }

  /** {@link Hold}: what the trial `args` found, every field held or not, and what it would
   * refuse of the call's own records. */
  async tried(
    args: FunctionArgs<EmbeddedComponent["chunks"]["hold"]>,
  ): Promise<{ held: boolean; refused?: Refused }> {
    return await Folds.try(this.ctx, this.installation, args);
  }

  /** What each record's receipt keeps of the call: its held verdicts, and each field the call
   * held bare as the push answers it, on every record that logged it, so a resend of any of them is
   * answered it again ({@link Resent}). */
  #kept(bare: readonly Held[]): { counter: number; held?: HeldVerdicts; bare?: Bare[][] }[] {
    const kept = new Map<number, { counter: number; held?: HeldVerdicts }>();
    const answered = new Map<number, Bare[]>();
    for (const { counter, held } of this.#verdicts)
      kept.set(counter, { counter, held: Judged.encode(held) });
    for (const holding of bare) {
      const field: Bare = {
        field: holding.place.field,
        digest: holding.row,
        own: holding.head.own,
      };
      for (const counter of new Set(holding.logged.map(({ record }) => record))) {
        if (!kept.has(counter)) kept.set(counter, { counter });
        const fields = answered.get(counter);
        if (fields === undefined) answered.set(counter, [field]);
        else fields.push(field);
      }
    }
    return [...kept.values()]
      .map((entry) => {
        const fields = answered.get(entry.counter);
        return fields === undefined ? entry : { ...entry, bare: Paged.encode(fields) };
      })
      .sort((a, b) => compare(a.counter, b.counter));
  }
}
