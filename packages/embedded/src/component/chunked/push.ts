/**
 * A push call's fields held as chunks (hybrid H): each field's `S`, read once a call on a stale
 * snapshot at its first record, and moved by each record of the call in turn. A
 * record is prepared before its handler runs (its reads answer `render(S)`, its declared argument
 * is `render(S + edit)`, its ops admitted), judged once it ran (applied when it wrote
 * `render(S + ops)`, retracted when it kept what it read, replaced by the deployment's correction
 * otherwise), and the call's rows are logged once at its end, one row a field, each with the wake
 * of its settle.
 */
import { ConvexError, type Value } from "convex/values";

import { Addressed } from "./addressed";
import { Lineage } from "../sequenced/lineage";
import {
  Admit,
  type Cause,
  type Event,
  type Fielded,
  type Prep,
  type Stepped,
  type Wrote as Left,
} from "./admit";
import type { Kept } from "./applied";
import type { Further } from "./further";
import type { Doc } from "../server";
import { Folds as Chunked } from "./folds";
import { Head } from "./head";
import { Judged } from "../sequenced/judged";
import { Log, type Entry } from "./log";
import { type Logged, Records, writerTie } from "./records";
import { type Snap, Snapshot } from "./snapshot";
import { FIRST, type Pair, type Version, digest } from "./version";
import type { Edited } from "../../sequence/chunk/fold";
import { Row } from "../../sequence/chunk/op";
import { Values } from "../../sequence/values";
import type { Kind } from "../../sequence/schema";
import { hostedError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import type { Usage } from "../../lib/limit";
import type { Bare, HeldVerdicts, Refused } from "../sequenced/answers";
import { compare } from "../../lib/compare";
import type { HeldAnswer, HeldCall, HeldField, Pushed as Sent, Wrote } from "../../server/batch";
import type { Landed } from "../../server/batch";
import type { Wake } from "../../server/settles";
import { HeldKind } from "../../server/held";
import { Transport } from "../../server/transport";
import { record as recordOf } from "../../lib/record";
import { Unminted } from "../../server/unminted";
import { Respelled as Names } from "../../server/respelled";
import { Paged } from "../../server/paged";
import type { Checked, Entered, Holds as Holding, Place, Source } from "./source";
import { Unpushed } from "./unpushed";
import type {
  Adopted,
  Applied,
  Behind,
  Born,
  Faithful,
  Hold,
  Inserted,
  Prepared as Carried,
  Rekeyed,
  Removed,
  Unlanded,
  Woken,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Holds, Turn, Verdicts } from "../../../../../docs/spec/fields/merge.yaml";
import type { Resent } from "../../../../../docs/spec/sync/reclaim.yaml";
import type { Respelled } from "../../../../../docs/spec/fields/lineage.yaml";
import type { Commands } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Seated as SeatedLaw } from "../../../../../docs/spec/mutations/nested.yaml";
import type { Runs as RunsLaw } from "../../../../../docs/spec/mutations/replay.yaml";
import type { Patch } from "../../../../../docs/spec/mutations/revisions.yaml";
import type { Replay } from "../../../../../docs/spec/runtime/limits/transactions.yaml";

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

/** A record prepared, or refused: the call answers the refusal ({@link Push.reject}) or, for a
 * record prepared ahead of its run, drops it ({@link Push.drop}). */
export type Preparation =
  | { readonly kind: "ready"; readonly held: readonly Prepared[] }
  | { readonly kind: "refused" };

/** A record as the push prepares and judges it: its counter and its held entries. */
type Pushed = Pick<Sent, "counter" | "held">;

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
  /** {@link Hold} */
  wrote?: true;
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

export class Push {
  readonly #fields = new Map<string, Held>();
  /** Each record's rows of a field, decoded once, by field and record counter. */
  readonly #edits = new Map<string, Edited[]>();
  /** Every record's rows of a field as its check reads them, one encoding a record. */
  readonly #ops = new Map<string, ArrayBuffer[]>();
  readonly #verdicts: { counter: number; held: HeldAnswer[] }[] = [];
  #viewed: Map<string, Viewed> | undefined;
  /** Each refused record's cause, as its receipt names it. */
  readonly #causes = new Map<number, string>();
  /** Each record's admission, by its counter. */
  readonly #admits = new Map<number, Admit>();
  /** Each row's held fields the call reads, by row. */
  readonly #rows = new Map<string, Set<string>>();
  /** The fields a record of the call named, and those of them moved since they were handed. */
  readonly #named = new Set<Held>();
  readonly #dirty = new Set<Held>();
  /** Each table holding a field a record of the call named, with the least counter that named
   * one there. */
  readonly #tables = new Map<string, number>();
  /** Each chunk's parts a further read answered, by field, control version and chunk. */
  readonly #furthered = new Map<string, readonly Doc<"chunkBodies">[]>();

  /** `places`: every held field the call's records carry; `held`: each record's entries; `born`:
   * each row a record the call runs inserts, by table and hosted id. */
  constructor(
    private readonly source: Source,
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
        this.#edits.set(Push.#key(entry.field, entry.counter), edits);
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
      const key = Push.#at(place.table, place.rowId, place.name);
      if (!out.has(key)) out.set(key, place);
    }
    for (const { table, rowId, lineage } of new Map(
      rows.map((row) => [`${row.table}\u0000${row.rowId}`, row] as const),
    ).values())
      for (const [name, kind] of kinds.get(table) ?? []) {
        const key = Push.#at(table, rowId, name);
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
        const docs = await this.source.bodies(field, unread, version);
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
  /** Whether `place`'s row is one a record of the call inserts. */
  #born(place: Place): boolean {
    return this.born.has(`${place.table}\u0000${place.rowId}`);
  }

  /** {@link Behind}: every field's `S` in one read on the stale snapshot, which is the
   * transaction's own ({@link Snapshot}), beside each row as the push's run read it, so the push
   * reads no chunk in its transaction. A field of a row a record of the call inserts is read
   * nowhere: it holds no document and its row no value before the call ({@link Born}), so the
   * check reads only the writer's documents for it. */
  async #view(): Promise<Map<string, Viewed>> {
    if (this.#viewed !== undefined) return this.#viewed;
    const read = this.places.filter((place) => !this.#born(place));
    const checked = await this.source.check({
      writer: this.call.writer,
      whole: this.call.whole,
      fields: read.map((place) => ({ ...place, ops: this.#ops.get(place.field) ?? [] })),
    });
    const viewed = new Map<string, Viewed>();
    for (const [at, { field }] of read.entries()) {
      const each = checked.fields[at];
      if (each !== undefined)
        viewed.set(field, {
          ...each,
          snap: Snapshot.join(each.snap, checked.writer),
          current: true,
        });
    }
    const now = this.source.now;
    for (const place of this.places) {
      const kind = this.source.kind(place.table, place.name);
      if (kind === undefined || !this.#born(place)) continue;
      const { value, digest } = this.source.stored(place.field);
      viewed.set(place.field, {
        value,
        digest,
        snap: Snapshot.join(Snapshot.born(place.field, this.call.writer, now), checked.writer),
        bytes: 0,
        current: true,
      });
    }
    this.#viewed = viewed;
    return viewed;
  }

  async #open(held: Place, kind: Kind): Promise<Held> {
    const place = { field: held.field, table: held.table, rowId: held.rowId, name: held.name };
    const checked = (await this.#view()).get(held.field);
    if (checked === undefined) throw hostedError("EMBEDDED_INVARIANT", "a held field unviewed");
    const asked = {
      field: held.field,
      kind,
      writer: this.call.writer,
      digest: checked.digest,
      ops: this.#ops.get(held.field) ?? [],
      ...(this.#born(place) ? { born: true } : {}),
    };
    const head = await Head.open(checked.snap, asked, kind, checked.value, this.#further);
    return {
      place,
      kind,
      checked: {
        value: checked.value,
        snap: checked.snap,
        bytes: checked.bytes,
        ...(checked.entry === undefined ? {} : { entry: checked.entry }),
      },
      stored: true,
      physical: checked.digest,
      head,
      started: checked.snap.heads.length > 0,
      row: checked.digest,
      digested: { value: checked.value, digest: checked.digest },
      logged: [],
      pending: [],
      stage: { kind: "applied", ahead: 0 },
      moved: true,
    };
  }

  /** `S` again from the call's snapshot with the records the call logged so far, then those of
   * `kept`: a record that did not run left its ops in `S`. A base the call kept stands for every
   * record logged before it, so a rebuild applies only the records since. */
  async #rebuild(holding: Held, kept: Held["pending"] = []): Promise<void> {
    const head = await this.#reopened(holding);
    for (const { ops } of kept) await Push.#applied(head, ops);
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
    const parts = await this.source.kept(
      holding.place.field,
      holding.pair?.control ?? FIRST,
      holding.pair?.control === undefined ? undefined : holding.pair.seed,
    );
    const undone = parts === undefined ? undefined : Chunked.undone(parts, this.call.writer);
    if (undone === undefined) return false;
    const head = await this.#reopened(holding);
    const read = await head.render();
    if ((await Push.#applied(head, ops)) !== undefined) return false;
    for (const { index, edits } of undone)
      if ((await Push.#applied(head, edits, index)) !== undefined) return false;
    const rendered = await head.render();
    return (
      Values.equal(spelling.written(rendered), written) ||
      Values.equal(new Unminted(holding.kind, read).written(rendered), written)
    );
  }

  async #reopened(holding: Held): Promise<Head> {
    const { checked, place, kind, base } = holding;
    const head = await Head.open(
      checked.snap,
      {
        field: place.field,
        kind,
        writer: this.call.writer,
        digest: Push.#digest(holding, checked.value),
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
      await Push.#applied(head, Records.folded(logged));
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
    const ahead = Push.#ahead(holding);
    if (ahead > 0)
      await this.#rebuild(holding, holding.pending.slice(0, holding.pending.length - ahead));
  }

  /** What `record` was prepared ahead, where every held field it names stands at it. */
  #stands(record: Pushed): Prepared[] | undefined {
    const out: Prepared[] = [];
    for (const held of record.held ?? []) {
      const holding = this.#fields.get(held.field);
      const next =
        holding === undefined || Push.#ahead(holding) === 0
          ? undefined
          : holding.pending[holding.pending.length - Push.#ahead(holding)];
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
      for (const edited of edits.get(Push.#key(held.field, held.counter)) ?? [])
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
      holding.physical === Push.#digest(holding, holding.checked.value) &&
      Values.equal(read, holding.checked.value)
    );
  }

  static #ahead(this: void, holding: Held): number {
    return holding.stage.kind === "applied" ? holding.stage.ahead : 0;
  }

  /** A record before its handler runs. `value`: a row's field as the call's earlier records left
   * it, for a row the call inserted; a record past {@link Commands} is refused. {@link Unlanded} */
  async prepare(record: Pushed, hosted: (id: string) => string | undefined): Promise<Preparation> {
    const spelling = new Names(hosted);
    const again =
      record.held === undefined || record.held.length === 0 ? undefined : this.#stands(record);
    const prep: Prep =
      again !== undefined
        ? "again"
        : Push.#commands(record, this.#edits) > LIMITS.recordCommands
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
      const kind = HeldKind.decode(this.source.kind(held.table, held.name));
      const edits = this.#edits.get(Push.#key(held.field, held.counter));
      if (kind === undefined || edits === undefined) {
        const unheld = this.#step(record, { kind: "field", fielded: { kind: "unheld" } });
        return await this.#done(record, unheld, touched);
      }
      let holding = this.#fields.get(held.field);
      if (holding === undefined) {
        holding = await this.#open(held, kind);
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
      if (holding.head.replaced(held.pair)) throw new ConvexError({ [Transport.REKEY]: true });
      if (holding.head.restored(held.pair, holding.checked.entry)) {
        const restored = this.#step(record, { kind: "field", fielded: { kind: "restored" } });
        return await this.#done(record, restored, touched);
      }
      if (holding.pending.length === 0) Push.#base(holding);
      const before = holding.pending.at(-1);
      const read = await Push.#render(holding);
      const named = new Unminted(kind, holding.checked.value).written(read);
      if (
        holding.started &&
        holding.logged.length === 0 &&
        holding.pending.length === 0 &&
        !this.#born(holding.place) &&
        Push.#digest(holding, read) !== holding.row &&
        (named === undefined || digest(named) !== holding.row)
      )
        throw Unpushed.encode({ kind: "held" });
      touched.push(holding);
      const fielded: Fielded = holding.head.moved(held.pair)
        ? { kind: "moved" }
        : {
            kind: "checked",
            check: await holding.head.admit(edits),
            view: "current",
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
        ...(Push.#stored(holding, read) ? {} : { read }),
        ...(held.argument === undefined ? {} : { argument: held.argument, expected }),
        digest: Push.#digest(holding, expected),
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

  /** Whether `error` is a judge's unread throw, which ends the call rolled back whole. */
  static unread(this: void, error: unknown): boolean {
    return (
      error instanceof ConvexError && Reflect.get(Object(error.data), "embeddedUnread") === true
    );
  }

  /** {@link Rekeyed} */
  static rekeyed(this: void, error: unknown): boolean {
    return error instanceof ConvexError && recordOf(error.data)?.[Transport.REKEY] === true;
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
    if (this.#step(record, { kind: "ran" }).state.kind !== "executed")
      throw hostedError("EMBEDDED_INVARIANT", "a held record judged unprepared");
    const answers: HeldAnswer[] = [];
    for (const held of record.held ?? []) {
      const holding = this.#fields.get(held.field);
      if (holding === undefined) throw hostedError("EMBEDDED_INVARIANT", "a held field unprepared");
      if (holding.pending.length <= Push.#ahead(holding))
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
      if (left?.seated === true) holding.physical = undefined;
      if (left?.written !== undefined) holding.row = digest(left.written);
      else if (left?.respelled !== undefined) holding.row = left.respelled;
      else if (left !== undefined && left.unwritten !== true)
        holding.row =
          (left.unminted === true ? prepared.prepared.unminted : undefined) ??
          prepared.prepared.digest;
      else if (left?.seated === true && prepared.prepared.read !== undefined)
        holding.row = digest(prepared.prepared.read);
      const restored =
        left?.restored === true &&
        left.written !== undefined &&
        (await this.#faithful(holding, prepared.ops, left.written, spelling));
      const spelled =
        !restored &&
        (rewritten !== undefined ||
          (left?.written !== undefined &&
            Values.equal(spelling.written(prepared.expected), left.written)));
      const each = Push.#left(left, spelled, restored);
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
              });
              kept = Push.#ran(holding.pending, ran);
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
                });
                answers.push({ verdict: "applied" });
                break;
              case "retracted":
                holding.logged.push({
                  record: record.counter,
                  counter: held.counter,
                  ops,
                  retracted: true,
                });
                if (holding.stage.kind === "applied") await this.#rebuild(holding);
                else {
                  kept = Push.#ran(holding.pending, ran);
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
              kept = Push.#ran(holding.pending, ran);
              holding.stage = { kind: "applied" as const, ahead: 0 };
              holding.pending.splice(0);
            } else if (holding.pending.length > 0) {
              kept = respelled ? Push.#ran(holding.pending, ran) : [];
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

  /** {@link SeatedLaw}: the call's run wrote `rows`, so the call no longer knows what they hold. */
  written(rows: readonly { table: string; rowId: string }[]): void {
    for (const { table, rowId } of rows)
      for (const field of this.#rows.get(`${table}\u0000${rowId}`) ?? []) {
        const holding = this.#fields.get(field);
        if (holding === undefined) continue;
        holding.wrote = true;
        holding.physical = undefined;
      }
  }

  /** {@link Carried}: what the handler left of a field, as its judge takes it. */
  static #left(this: void, left: Wrote | undefined, respelled: boolean, restored: boolean): Left {
    if (left?.kept === true) return "kept";
    if (restored) return "none";
    if (left?.written === undefined && left?.respelled === undefined) return "none";
    return respelled ? "respelled" : "other";
  }

  /** {@link Hold}, {@link Holds}, {@link Woken}, {@link Behind}, {@link Adopted}, {@link Replay}:
   * the fields born in the call as the push answers them, the rows whose settle the call wakes, and
   * each fold its run writes into its row. */
  async log(
    identity?: string,
    after: Partial<Usage> = {},
  ): Promise<{ landed: Landed[]; woken: Wake[]; entered: readonly Entered[] }> {
    const logged: { holding: Held; last: number; row: Line }[] = [];
    let deployed: number | undefined;
    for (const holding of this.#fields.values()) {
      await this.#restore(holding);
      const last = holding.logged[holding.logged.length - 1];
      if (last === undefined) continue;
      deployed = Math.max(deployed ?? 0, holding.head.counter);
      logged.push({
        holding,
        last: last.counter,
        row: this.#line(holding, holding.logged, identity),
      });
    }
    if (logged.length === 0 && this.call.forget.length === 0)
      return { landed: [], woken: [], entered: [] };
    const bare = logged.filter(({ holding }) => this.#born(holding.place));
    const { writer } = this.call;
    const handed = logged.filter(({ holding }) => !this.#born(holding.place));
    const verdicts = this.#kept(bare.map(({ holding }) => holding));
    const folded =
      handed.length === 0
        ? { held: new Set<string>(), entered: [] }
        : await this.source.hold(
            handed.map(({ holding, row }) => this.#holds(holding, row)),
            {
              bytes: after.bytesWritten ?? 0,
              documents: after.documentsWritten ?? 0,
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
      woken.set(`${table}\u0000${rowId}`, { table, rowId });
    }
    let through: number | undefined;
    for (const { holding, last } of logged)
      if (held.has(holding.place.field)) through = Math.max(through ?? last, last);
    await this.source
      .log(
        {
          writer,
          rows: left.map(({ row }) => row),
          forget: this.call.forget,
          ...(deployed === undefined ? {} : { deployed }),
          ...(through === undefined ? {} : { held: through }),
        },
        verdicts,
      )
      .catch(async (error: unknown) => {
        throw (await this.source.refuse(error)) ?? error;
      });
    return { landed, woken: [...woken.values()], entered: folded.entered };
  }

  /** The log's row of `holding`'s `logged` records. */
  #line(holding: Held, logged: Held["logged"], identity: string | undefined): Omit<Line, "wake"> {
    return {
      field: holding.place.field,
      rowId: holding.place.rowId,
      name: holding.place.name,
      records: stored(new Records(logged).encode(this.call.writer)),
      last: logged[logged.length - 1]?.counter ?? 0,
      seq: (logged[0]?.record ?? 0) + 1,
      ...(identity === undefined ? {} : { principal: identity }),
      ...(holding.pair === undefined ? {} : { pair: holding.pair }),
      ...(holding.started ? {} : { seed: Push.#digest(holding, holding.checked.value) }),
    };
  }

  /** `holding` as the push's hold folds it, its own records `row`'s. */
  #holds(holding: Held, row: Omit<Line, "wake">): Holding {
    const { place, kind } = holding;
    const { records, seed, pair, principal } = row;
    return {
      place,
      kind,
      own: {
        writer: this.call.writer,
        records,
        ...(seed === undefined ? {} : { seed }),
        ...(pair === undefined ? {} : { pair }),
        ...(principal === undefined ? {} : { principal }),
      },
      ...(holding.started ? {} : { unstarted: true as const }),
      ...(holding.started && holding.head.indexed !== undefined
        ? { named: { writer: this.call.writer, ...holding.head.indexed } }
        : {}),
      read: holding.checked.value,
      digest: Push.#digest(holding, holding.checked.value),
      ...(holding.started ? { viewed: holding.head.field.control.version.counter } : {}),
      ...(holding.wrote ? {} : { leaves: holding.physical ?? holding.row }),
      logged: Log.bytes(this.call.writer, row),
    };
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
