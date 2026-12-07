import { ConvexError, type Infer, v } from "convex/values";

import { compare } from "../lib/compare";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { hostedError } from "../lib/error";
import { Reader } from "../lib/reader";
import { Writer } from "../lib/writer";
import { Rank as Held } from "../sequence/chunk/rank";
import { Header } from "../sequence/room/header";
import { Marks } from "../sequence/room/marks";
import { type Era, Rank } from "../sequence/room/rank";
import { Reference } from "../sequence/room/reference";
import { Replicas } from "./sequenced/replicas";
import type { MutationCtx, QueryCtx } from "./server";
import type {
  Ranked,
  Room as RoomLaw,
  Superseded as SupersededLaw,
} from "../../../../docs/spec/sync/peers.yaml";
import type { Audience } from "../../../../docs/spec/fields/sealed.yaml";

/**
 * A room frame a record's push carries ({@link Ranked}): its room's id, the audience row's id,
 * which a successor root keeps, the header's order fields as `Header.encode` writes them, and its
 * author's device key's Ed25519 signature of the frame's digest (`Room.digest`).
 */
export const roomFrameValidator = () =>
  v.object({ room: v.string(), header: v.bytes(), signature: v.bytes() });
export type RoomFrame = Infer<ReturnType<typeof roomFrameValidator>>;

/** A cell by its row and its name in its fold unit: a plain field, or a collaborative field. */
export const cellValidator = () =>
  v.object({ table: v.string(), rowId: v.string(), cell: v.string() });
export type Cell = Infer<ReturnType<typeof cellValidator>>;

/** {@link SupersededLaw}: a foreign room record its claimant placed unadmitted and overwrote blindly,
 * by its writer and counter and its signed frame, with the cells it overwrote in plain. */
export const roomClaimValidator = () =>
  v.object({
    writer: v.string(),
    counter: v.number(),
    frame: roomFrameValidator(),
    cells: v.array(cellValidator()),
  });
export type RoomClaim = Infer<ReturnType<typeof roomClaimValidator>>;

/** A fold unit a record renders in its push: its row, its unit (the plain fields, `""`, or a
 * collaborative field's name), the room its row is in where the run's row names it, and the
 * cells the record wrote in it. */
export const roomUnitValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    unit: v.string(),
    room: v.optional(v.string()),
    cells: v.array(v.string()),
  });
export type RoomUnit = Infer<ReturnType<typeof roomUnitValidator>>;

/** {@link Audience}: a sealed write's audience row as the record's run left its row, and the
 * sender handle its envelope's header names (fields/sealed.yaml, Envelope), 16 hex digits. */
export const sealedHandleValidator = () =>
  v.object({ table: v.string(), row: v.string(), handle: v.string() });
export type SealedHandle = Infer<ReturnType<typeof sealedHandleValidator>>;

/** What a record's push carries for its rooms, beside what its run did. */
export const roomPushValidator = () =>
  v.object({
    frames: v.optional(v.array(roomFrameValidator())),
    claims: v.optional(v.array(roomClaimValidator())),
    units: v.optional(v.array(roomUnitValidator())),
    sealed: v.optional(v.array(sealedHandleValidator())),
    /** The cells the run read, `table\0rowId\0field`: every top field it accessed, each index
     * and filter field of the rows its ranges met, every field of a row it used whole, which a
     * claim's cells must not be among. */
    read: v.optional(v.array(v.string())),
    /** Every write the run made is a plain field of an existing row: no insert, delete, schedule,
     * upload, file or collaborative op. */
    plain: v.optional(v.literal(true)),
  });
export type RoomPush = Infer<ReturnType<typeof roomPushValidator>>;

/** A frame its author's directory key verified: its room, its header, and its 60 B reference. */
interface Verified {
  readonly room: string;
  readonly header: Header;
  readonly digest: string;
  readonly reference: Reference;
  readonly bytes: ArrayBuffer;
}

/** A record a render took in: its writer and counter where a device's record carries it, and its
 * room frame's reference where one made it. */
export interface Rendered {
  readonly writer?: string;
  readonly counter?: number;
  readonly reference?: Reference;
}

/** A fold unit as the answer carries it with its row's cells. */
export interface Unit {
  readonly unit: string;
  readonly marks: ArrayBuffer;
  readonly sources: ArrayBuffer;
  readonly cells: { cell: string; source: number }[];
}

const SIGNATURE = 64;
const REFERENCE = 60;

/**
 * A room's deployment state ({@link Ranked}, {@link SupersededLaw}): each room record's reference,
 * read from the header its push carries and verified under its writer's directory key; each fold
 * unit's marks and cell sources, written only by the transaction that renders the unit; and the
 * claims a later blind write made, which admission reads by the claimed header's digest alone.
 */
export class Room {
  readonly #keys = new Map<string, CryptoKey | null>();

  constructor(private readonly ctx: MutationCtx) {}

  /** {@link Ranked}: the record's frames, verified, each reference kept beside its record once. */
  async admit(writer: string, counter: number, frames: readonly RoomFrame[]): Promise<Verified[]> {
    const out: Verified[] = [];
    for (const frame of frames) {
      const verified = await this.#verify(writer, frame);
      if (verified === undefined || verified.header.malformed)
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "A room frame's header does not verify under its writer's device key.",
        );
      const held = await this.ctx.db
        .query("roomRecords")
        .withIndex("by_record", (q) => q.eq("writer", writer).eq("counter", counter))
        .collect();
      if (!held.some(({ digest }) => digest === verified.digest))
        await this.ctx.db.insert("roomRecords", {
          writer,
          counter,
          room: verified.room,
          digest: verified.digest,
          reference: verified.bytes,
        });
      out.push(verified);
    }
    return out;
  }

  /**
   * {@link SupersededLaw}: each claim of the applied record `by` that stands, one `superseded` row a
   * cell: the claimed header verifies under its writer's directory key and states the claimed
   * writer and counter, its record is above its writer's `readyThrough`, and the claimant wrote the
   * cell and read none of the claimed cells.
   */
  async claim(
    by: { writer: string; counter: number },
    claims: readonly RoomClaim[],
    wrote: ReadonlySet<string>,
    read: ReadonlySet<string>,
  ): Promise<number> {
    let standing = 0;
    for (const { writer, counter, frame, cells } of claims) {
      if (cells.some((cell) => read.has(Room.cell(cell)))) continue;
      const verified = await this.#verify(writer, frame);
      if (
        verified === undefined ||
        Hex.encode(verified.header.writer) !== writer ||
        verified.header.counter !== BigInt(counter)
      )
        continue;
      const admission = await Replicas.row(this.ctx.db, writer);
      if (admission !== null && counter <= admission.readyThrough) continue;
      for (const cell of cells) {
        if (!wrote.has(Room.cell(cell))) continue;
        await this.ctx.db.insert("superseded", {
          digest: verified.digest,
          ...cell,
          ...by,
          claimed: writer,
          at: counter,
        });
        standing += 1;
      }
    }
    return standing;
  }

  /**
   * {@link SupersededLaw}: refuses a record every write of which is a standing claimed cell,
   * `EMBEDDED_REJECTED` `superseded`, its run rolling back with it; a record admitted otherwise
   * takes its claims' rows with its verdict.
   */
  async supersede(
    frames: readonly Verified[],
    cells: readonly Cell[],
    plain: boolean,
  ): Promise<void> {
    const claimed = new Set<string>();
    const rows = [];
    for (const { digest } of frames)
      for (const row of await this.ctx.db
        .query("superseded")
        .withIndex("by_digest", (q) => q.eq("digest", digest))
        .collect()) {
        claimed.add(Room.cell(row));
        rows.push(row._id);
      }
    if (
      plain &&
      cells.length > 0 &&
      claimed.size > 0 &&
      cells.every((cell) => claimed.has(Room.cell(cell)))
    )
      throw new ConvexError({
        code: "EMBEDDED_REJECTED",
        reason: "superseded",
        message: "A later record of another member overwrote every cell this room record writes.",
      });
    for (const id of rows) await this.ctx.db.delete("superseded", id);
  }

  /**
   * {@link SupersededLaw}: the claims of `writer`'s record `counter` go at its verdict, a refusal
   * whose run rolled back its admission with it; the claims of each of its records at once at its
   * replica's retirement, `counter` none, for no push of it follows.
   */
  async release(writer: string, counter?: number): Promise<number> {
    const rows = await this.ctx.db
      .query("superseded")
      .withIndex("by_claimed", (q) =>
        counter === undefined ? q.eq("claimed", writer) : q.eq("claimed", writer).eq("at", counter),
      )
      .collect();
    for (const { _id } of rows) await this.ctx.db.delete("superseded", _id);
    return rows.length;
  }

  /**
   * {@link Audience}: refuses a record whose sealed write carries an envelope sealed to a keyring
   * other than the one its row's audience, as its run leaves it, roots now, `EMBEDDED_REJECTED`
   * `moved`. The envelope names its keyring only by its sender handle, so the keyring is the one
   * whose filed sender records the handle names: a handle of the current root's admits; one of
   * other keyrings' alone, or of none filed, refuses, for a device appends its sender record before
   * any push that seals under it (sync/keys.yaml, Ordered). What a device states never decides it.
   */
  async moved(sealed: readonly SealedHandle[]): Promise<void> {
    for (const { table, row, handle } of sealed) {
      const current = await this.ctx.db
        .query("keyrings")
        .withIndex("by_table_and_row_and_successor", (q) =>
          q.eq("table", table).eq("row", row).eq("successor", undefined),
        )
        .first();
      if (current === null) continue;
      const named = await this.ctx.db
        .query("senders")
        .withIndex("by_sender", (q) => q.gte("sender", handle).lt("sender", `${handle}g`))
        .collect();
      if (!named.some(({ keyring }) => keyring === current._id))
        throw new ConvexError({
          code: "EMBEDDED_REJECTED",
          reason: "moved",
          message: "A sealed write's envelope is sealed to an audience its row no longer has.",
        });
    }
  }

  /**
   * {@link Ranked}: the room references of `taken`, records a render of a row of `room` took in in
   * its order, each beside its writer and counter, a record framing two rooms by its frame of
   * `room`; one range a writer, a record no frame of `room` made named by its writer and counter
   * alone.
   */
  async references(
    taken: readonly { writer: string; counter: number }[],
    room: string,
  ): Promise<Rendered[]> {
    const spans = new Map<string, { low: number; high: number }>();
    for (const { writer, counter } of taken) {
      const span = spans.get(writer);
      spans.set(writer, {
        low: Math.min(span?.low ?? counter, counter),
        high: Math.max(span?.high ?? counter, counter),
      });
    }
    const held = new Map<string, Reference>();
    for (const [writer, { low, high }] of spans)
      for (const { counter, reference, room: framed } of await this.ctx.db
        .query("roomRecords")
        .withIndex("by_record", (q) =>
          q.eq("writer", writer).gte("counter", low).lte("counter", high),
        )
        .collect())
        if (framed === room)
          held.set(`${writer}:${counter}`, Reference.decode(new Reader(new Uint8Array(reference))));
    return taken.map(({ writer, counter }) => {
      const reference = held.get(`${writer}:${counter}`);
      return { writer, counter, ...(reference === undefined ? {} : { reference }) };
    });
  }

  /**
   * {@link Ranked}: the rank each record of `writer` from `low` through `high` folds its held ops
   * at on a row of `room`: its frame of that room's order under the room's principal, a record
   * framing two rooms ranking in each by its own frame there; none for a record no frame of
   * `room` made.
   */
  async ranks(writer: string, low: number, high: number, room: string): Promise<Map<number, Held>> {
    const ranks = new Map<number, Held>();
    for (const { counter, room: framed, reference } of await this.ctx.db
      .query("roomRecords")
      .withIndex("by_record", (q) =>
        q.eq("writer", writer).gte("counter", low).lte("counter", high),
      )
      .collect())
      if (framed === room)
        ranks.set(
          counter,
          Held.room(
            Held.roomed(framed),
            Reference.decode(new Reader(new Uint8Array(reference))).rank(0),
          ),
        );
    return ranks;
  }

  /**
   * {@link Ranked}: a held or collaborative field's fold of a row of `room` took in `taken`: its
   * unit, the field, takes their marks and its cell its last record's source.
   */
  async folded(
    { table, rowId, name }: { table: string; rowId: string; name: string },
    taken: readonly { writer: string; counter: number }[],
    room: string,
  ): Promise<void> {
    if (taken.length > 0)
      await this.render({ table, rowId, unit: name }, await this.references(taken, room), [name]);
  }

  /**
   * {@link Ranked}: the render of `unit` took in `records`, in its order: each room author's mark
   * moves one past its turn, and each of `cells` names as its source the last record's reference,
   * or, where no room frame made that record, its synthesized source. One document a unit, which
   * only the transaction that writes the unit's row writes.
   */
  async render(
    { table, rowId, unit }: Pick<RoomUnit, "table" | "rowId" | "unit">,
    records: readonly Rendered[],
    cells: readonly string[],
  ): Promise<void> {
    const last = records.at(-1);
    if (last === undefined) return;
    const held = await this.ctx.db
      .query("roomUnits")
      .withIndex("by_unit", (q) => q.eq("table", table).eq("rowId", rowId).eq("unit", unit))
      .unique();
    const marks =
      held === null ? new Marks() : Marks.decode(new Reader(new Uint8Array(held.marks)));
    for (const { reference } of records)
      if (reference !== undefined) marks.take(reference.author, reference.turn);
    const sources = held === null ? [] : Room.#sources(held.sources);
    const named = new Map((held?.cells ?? []).map(({ cell, source }) => [cell, sources[source]]));
    const source =
      last.reference ??
      Room.#synthesized({ table, rowId, unit }, last, held, sources, named, cells, records);
    const bytes = Writer.encode((out) => source.encode(out), REFERENCE);
    for (const cell of cells) named.set(cell, bytes);
    const kept: Uint8Array[] = [];
    const at = new Map<string, number>();
    const cellsOut = [...named]
      .flatMap(([cell, source]) => {
        if (source === undefined) return [];
        const key = Hex.encode(source);
        let index = at.get(key);
        if (index === undefined) {
          index = kept.length;
          at.set(key, index);
          kept.push(source);
        }
        return [{ cell, source: index }];
      })
      .sort((a, b) => compare(a.cell, b.cell));
    const row = {
      table,
      rowId,
      unit,
      marks: Writer.encode((out) => marks.encode(out)).slice().buffer,
      sources: Writer.encode((out) => {
        out.count(kept.length);
        for (const source of kept) out.raw(source);
      }).slice().buffer,
      cells: cellsOut,
    };
    if (held === null) await this.ctx.db.insert("roomUnits", row);
    else await this.ctx.db.replace("roomUnits", held._id, row);
  }

  /**
   * {@link Ranked}: the source of a write no room frame made: the reserved room author 0, the
   * committing record's counter as its turn (0 for the deployment's own mutation, which no device
   * record carries), its digest under `sync/room-source` over that record's writer and counter, or,
   * for the deployment's own, over the unit and the sources and marks it held before, so each is
   * apart from every other and from every frame's; the greatest era the unit's sources and this
   * render's references name, which no later frame of the room stands below; and one depth above
   * the deepest source of that era it replaced, 1 where it replaced none.
   */
  static #synthesized(
    this: void,
    { table, rowId, unit }: Pick<RoomUnit, "table" | "rowId" | "unit">,
    by: Rendered,
    held: { marks: ArrayBuffer; sources: ArrayBuffer } | null,
    sources: readonly Uint8Array[],
    named: ReadonlyMap<string, Uint8Array | undefined>,
    cells: readonly string[],
    records: readonly Rendered[],
  ): Reference {
    const decoded = sources.map((bytes) => Reference.decode(new Reader(bytes)));
    let era: Era = { successions: 0, removals: 0 };
    for (const { era: seen } of [
      ...decoded,
      ...records.flatMap(({ reference }) => (reference === undefined ? [] : [reference])),
    ])
      if (Rank.eras(seen, era) > 0) era = seen;
    let depth = 0n;
    for (const cell of cells) {
      const replaced = named.get(cell);
      if (replaced === undefined) continue;
      const reference = Reference.decode(new Reader(replaced));
      if (Rank.eras(reference.era, era) === 0 && reference.depth > depth) depth = reference.depth;
    }
    const digest = new Hasher(Domain.ROOM_SOURCE);
    if (by.writer !== undefined && by.counter !== undefined)
      digest
        .fixed(Hex.decode(by.writer) ?? new Uint8Array(16))
        .fixed(Writer.encode((out) => out.u64(BigInt(by.counter ?? 0)), 8));
    else
      digest
        .text(table)
        .text(rowId)
        .text(unit)
        .bytes(new Uint8Array(held?.marks ?? new ArrayBuffer(0)))
        .bytes(new Uint8Array(held?.sources ?? new ArrayBuffer(0)));
    return new Reference(
      { account: 0, device: 0 },
      Math.min(by.counter ?? 0, 0xffffffff),
      digest.finish(),
      era,
      depth + 1n,
    );
  }

  /** {@link Ranked}: the fold units of `rows`, each with its marks and its cells' sources. */
  static async units(
    this: void,
    db: QueryCtx["db"],
    rows: readonly { table: string; rowId: string }[],
  ): Promise<{ table: string; rowId: string; units: Unit[] }[]> {
    const out = [];
    for (const { table, rowId } of rows) {
      const units = await db
        .query("roomUnits")
        .withIndex("by_unit", (q) => q.eq("table", table).eq("rowId", rowId))
        .collect();
      if (units.length === 0) continue;
      out.push({
        table,
        rowId,
        units: units.map(({ unit, marks, sources, cells }) => ({ unit, marks, sources, cells })),
      });
    }
    return out;
  }

  /** A cell's key: its table, row and name. */
  static cell(this: void, { table, rowId, cell }: Cell): string {
    return `${table}\u0000${rowId}\u0000${cell}`;
  }

  /** A frame's digest, what its author's device key signs: `sync/room-frame` over the room's id
   * and the header, as `crates/remote/src/link/room.rs` builds it ({@link RoomLaw}). */
  static digest(this: void, room: string, header: Uint8Array): Uint8Array {
    return new Hasher(Domain.ROOM_FRAME).text(room).bytes(header).finish();
  }

  static #sources(this: void, bytes: ArrayBuffer): Uint8Array[] {
    const input = new Reader(new Uint8Array(bytes));
    return Array.from({ length: input.count() }, () => input.take(REFERENCE).slice());
  }

  async #verify(
    writer: string,
    { room, header, signature }: RoomFrame,
  ): Promise<Verified | undefined> {
    const key = await this.#key(writer);
    if (key === null || signature.byteLength !== SIGNATURE) return undefined;
    const bytes = new Uint8Array(header);
    const digest = Room.digest(room, bytes);
    const ed25519 = { name: "Ed25519" } as const;
    if (!(await crypto.subtle.verify(ed25519, key, signature, digest.slice()))) return undefined;
    let decoded: Header;
    try {
      decoded = Header.decode(bytes, digest);
    } catch {
      // A header that does not decode verifies nothing.
      return undefined;
    }
    const reference = new Reference(
      decoded.author,
      decoded.turn,
      decoded.digest,
      decoded.era,
      decoded.depth,
    );
    return {
      room,
      header: decoded,
      digest: Hex.encode(digest),
      reference,
      bytes: Writer.encode((out) => reference.encode(out), REFERENCE).slice().buffer,
    };
  }

  /** The directory key of `writer`'s device, imported once a call; none where it lists none. */
  async #key(writer: string): Promise<CryptoKey | null> {
    const cached = this.#keys.get(writer);
    if (cached !== undefined) return cached;
    const row = await this.ctx.db
      .query("directory")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .first();
    const raw = row === null ? undefined : Hex.decode(row.key);
    let key: CryptoKey | null = null;
    if (raw !== undefined)
      try {
        key = await crypto.subtle.importKey("raw", raw.slice(), { name: "Ed25519" }, false, [
          "verify",
        ]);
      } catch {
        // A key that is no point on the curve verifies nothing.
        key = null;
      }
    this.#keys.set(writer, key);
    return key;
  }
}
