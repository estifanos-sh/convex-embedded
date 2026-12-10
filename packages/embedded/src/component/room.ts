import { ConvexError, type Infer, v } from "convex/values";

import { compare } from "../lib/compare";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { hostedError } from "../lib/error";
import { Reader } from "../lib/reader";
import { type Op, readEntry } from "../lib/sealed";
import { Writer } from "../lib/writer";
import { Rank as Held } from "../sequence/chunk/rank";
import { Header } from "../sequence/room/header";
import { Marks } from "../sequence/room/marks";
import { type Author, type Era, Rank } from "../sequence/room/rank";
import { Reference } from "../sequence/room/reference";
import { decodeNamed, decodeScope, encodeScope, type Scope } from "../sequence/room/scope";
import { Replicas } from "./sequenced/replicas";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import type {
  Departed,
  Ranked,
  Room as RoomLaw,
  Scope as ScopeLaw,
  Superseded as SupersededLaw,
} from "../../../../docs/spec/sync/peers.yaml";
import type { Audience } from "../../../../docs/spec/fields/sealed.yaml";
import type { Staged, Succeeded } from "../../../../docs/spec/sync/keys.yaml";

/**
 * A room frame a record's push carries ({@link Ranked}): its room's id, the audience row's id,
 * which a successor root keeps, the header's order fields as `Header.encode` writes them, its
 * author's device key's Ed25519 signature of the frame's digest (`Room.digest`), and the rows it
 * arrives ({@link Departed}), each by its table and the id the frame names it by.
 */
export const roomFrameValidator = () =>
  v.object({
    room: v.string(),
    header: v.bytes(),
    signature: v.bytes(),
    arrivals: v.optional(v.array(v.object({ table: v.string(), rowId: v.string() }))),
  });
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

/** A frame the device key the room's logs give its author verified: its room, its header, and its
 * 60 B reference. */
interface Verified {
  readonly room: string;
  readonly header: Header;
  readonly digest: string;
  readonly reference: Reference;
  readonly bytes: ArrayBuffer;
}

/** {@link Ranked} */
export interface Rendered {
  readonly writer?: string;
  readonly counter?: number;
  readonly frame?: RenderedFrame;
}

/** {@link Ranked}; {@link Departed} */
export interface RenderedFrame {
  readonly scope: Scope;
  readonly reference: Reference;
  readonly arrives: boolean;
}

/** A fold unit as the answer carries it with its row's cells. */
export interface Unit {
  readonly unit: string;
  readonly marks: ArrayBuffer;
  readonly sources: ArrayBuffer;
  readonly cells: { cell: string; source: number }[];
  readonly epoch?: ArrayBuffer;
}

const SIGNATURE = 64;
const REFERENCE = 60;

/**
 * A room's deployment state ({@link Ranked}, {@link SupersededLaw}): each room record's reference,
 * read from the header its push carries, which names the record, and verified under the device key
 * the room's logs give its author ({@link RoomLaw}), never the directory's current row; each fold
 * unit's marks and cell sources, written only by the transaction that renders the unit; and the
 * claims a later blind write made, which admission reads by the claimed header's digest alone.
 */
export class Room {
  readonly #keys = new Map<string, { key: CryptoKey; era: Era } | null>();
  readonly #frames = new Map<string, ReadonlyMap<string, Reference>>();

  constructor(private readonly ctx: MutationCtx) {}

  /**
   * {@link Ranked}: the record's frames, verified, each reference kept beside its record once. A
   * frame whose header names another writer or counter than the record's, or that the device key
   * the room's logs give its author did not sign, is refused, never taken from the pusher's word.
   */
  async admit(writer: string, counter: number, frames: readonly RoomFrame[]): Promise<Verified[]> {
    const out: Verified[] = [];
    for (const frame of frames) {
      const verified = await this.#verify(frame);
      if (
        verified === undefined ||
        verified.header.malformed ||
        Hex.encode(verified.header.writer) !== writer ||
        verified.header.counter !== BigInt(counter)
      )
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "A room frame's header names another record, or its author's device key did not sign it.",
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
   * {@link SupersededLaw}: the claims the applied record `by` carries and those its writer's earlier
   * records passed on, each standing for it at a cell it overwrote blind, one `superseded` row a
   * cell: the claimed header verifies under the key the room's logs give its author and states the
   * claimed writer and counter, its record is above its writer's `readyThrough`, and the claimant
   * wrote the cell and read none of the claimed cells, nor listed their row's keys (the empty
   * field). A carried claim that does not stand at a cell passes on to the next record of `by`'s
   * writer that overwrites the cell blind.
   */
  async claim(
    by: { writer: string; counter: number },
    claims: readonly RoomClaim[],
    wrote: ReadonlySet<string>,
    read: ReadonlySet<string>,
  ): Promise<number> {
    const blind = (cell: Cell) =>
      !read.has(Room.cell(cell)) && !read.has(Room.cell({ ...cell, cell: "" }));
    let standing = await this.#taken(by, wrote, blind);
    for (const claim of claims) {
      const digest = await this.#claimed(claim);
      if (digest === undefined) continue;
      const stands = claim.cells.every(blind);
      for (const cell of claim.cells) {
        const row = { digest, ...cell, claimed: claim.writer, at: claim.counter };
        if (stands && wrote.has(Room.cell(cell))) standing += await this.#stand(row, by);
        else await this.ctx.db.insert("passed", { ...row, writer: by.writer });
      }
    }
    return standing;
  }

  /**
   * {@link SupersededLaw}: the claims of `writer`'s refused record pass on whole, each to the next
   * record of `writer` that overwrites its cell blind.
   */
  async pass(writer: string, claims: readonly RoomClaim[]): Promise<void> {
    for (const claim of claims) {
      const digest = await this.#claimed(claim);
      if (digest === undefined) continue;
      for (const cell of claim.cells)
        await this.ctx.db.insert("passed", {
          digest,
          ...cell,
          writer,
          claimed: claim.writer,
          at: claim.counter,
        });
    }
  }

  /** The digest of the claimed record's header, where it verifies under the key the room's logs
   * give its author, states the claimed writer and counter, and its record is still to be
   * admitted. */
  async #claimed({ writer, counter, frame }: RoomClaim): Promise<string | undefined> {
    const verified = await this.#verify(frame);
    if (
      verified === undefined ||
      Hex.encode(verified.header.writer) !== writer ||
      verified.header.counter !== BigInt(counter)
    )
      return undefined;
    const admission = await Replicas.row(this.ctx.db, writer);
    if (admission !== null && counter <= admission.readyThrough) return undefined;
    return verified.digest;
  }

  /** The claims `by`'s writer's earlier records passed on at the cells `by` overwrote blind, each
   * standing for it now; one indexed read where none was passed. */
  async #taken(
    by: { writer: string; counter: number },
    wrote: ReadonlySet<string>,
    blind: (cell: Cell) => boolean,
  ): Promise<number> {
    const passed = await this.ctx.db
      .query("passed")
      .withIndex("by_writer", (q) => q.eq("writer", by.writer))
      .first();
    if (passed === null) return 0;
    let standing = 0;
    for (const key of wrote) {
      const [table = "", rowId = "", cell = ""] = key.split("\u0000");
      if (!blind({ table, rowId, cell })) continue;
      const rows = await this.ctx.db
        .query("passed")
        .withIndex("by_writer", (q) =>
          q.eq("writer", by.writer).eq("table", table).eq("rowId", rowId).eq("cell", cell),
        )
        .collect();
      for (const { _id, digest, claimed, at } of rows) {
        standing += await this.#stand({ digest, table, rowId, cell, claimed, at }, by);
        await this.ctx.db.delete("passed", _id);
      }
    }
    return standing;
  }

  /** A claim standing for `by` at its cell, one `superseded` row however many records claim it. */
  async #stand(
    row: Cell & { digest: string; claimed: string; at: number },
    by: { writer: string; counter: number },
  ): Promise<number> {
    const held = await this.ctx.db
      .query("superseded")
      .withIndex("by_digest", (q) => q.eq("digest", row.digest))
      .collect();
    if (held.some((each) => Room.cell(each) === Room.cell(row))) return 0;
    await this.ctx.db.insert("superseded", { ...row, ...by });
    return 1;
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
    for (const { digest } of frames)
      for (const { _id } of await this.ctx.db
        .query("passed")
        .withIndex("by_digest", (q) => q.eq("digest", digest))
        .collect())
        await this.ctx.db.delete("passed", _id);
  }

  /**
   * {@link SupersededLaw}: the claims of `writer`'s record `counter` go at its verdict, a refusal
   * whose run rolled back its admission with it; the claims of each of its records at once at its
   * replica's retirement, `counter` none, for no push of it follows, with the claims its records
   * passed on, which no record of it takes now.
   */
  async release(writer: string, counter?: number): Promise<number> {
    const rows = await this.ctx.db
      .query("superseded")
      .withIndex("by_claimed", (q) =>
        counter === undefined ? q.eq("claimed", writer) : q.eq("claimed", writer).eq("at", counter),
      )
      .collect();
    for (const { _id } of rows) await this.ctx.db.delete("superseded", _id);
    const passed = await this.ctx.db
      .query("passed")
      .withIndex("by_claimed", (q) =>
        counter === undefined ? q.eq("claimed", writer) : q.eq("claimed", writer).eq("at", counter),
      )
      .collect();
    if (counter === undefined)
      passed.push(
        ...(await this.ctx.db
          .query("passed")
          .withIndex("by_writer", (q) => q.eq("writer", writer))
          .collect()),
      );
    for (const id of new Set(passed.map(({ _id }) => _id))) await this.ctx.db.delete("passed", id);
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
        .withIndex("by_table_and_row_and_status", (q) =>
          q.eq("table", table).eq("row", row).eq("status.kind", "keyed"),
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
   * `room`; a record no frame of `room` made named by its writer and counter alone.
   */
  async references(
    taken: readonly { writer: string; counter: number }[],
    room: string,
  ): Promise<Rendered[]> {
    const scope = decodeNamed(room);
    const out: Rendered[] = [];
    for (const { writer, counter } of taken) {
      const reference = (await this.#framed(writer, counter)).get(room);
      out.push({
        writer,
        counter,
        ...(reference === undefined ? {} : { frame: { scope, reference, arrives: false } }),
      });
    }
    return out;
  }

  /**
   * {@link Ranked}: the rank each of `counters` of `writer` folds its held ops at on a row of
   * `room`: its frame of that room's order under the room's principal, a record framing two rooms
   * ranking in each by its own frame there; none for a record no frame of `room` made.
   */
  async ranks(
    writer: string,
    counters: readonly number[],
    room: string,
  ): Promise<Map<number, Held>> {
    const ranks = new Map<number, Held>();
    for (const counter of counters) {
      const reference = (await this.#framed(writer, counter)).get(room);
      if (reference !== undefined)
        ranks.set(counter, Held.room(Held.roomed(room), reference.rank(0)));
    }
    return ranks;
  }

  /** {@link Ranked}: the frames of `writer`'s record `counter` by room, read once a transaction
   * whatever fields of the record's rows fold it. */
  async #framed(writer: string, counter: number): Promise<ReadonlyMap<string, Reference>> {
    const key = `${writer}:${counter}`;
    const known = this.#frames.get(key);
    if (known !== undefined) return known;
    const frames = new Map<string, Reference>();
    for (const { room, reference } of await this.ctx.db
      .query("roomRecords")
      .withIndex("by_record", (q) => q.eq("writer", writer).eq("counter", counter))
      .collect())
      frames.set(room, Reference.decode(new Reader(new Uint8Array(reference))));
    this.#frames.set(key, frames);
    return frames;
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
   * in its frame's scope moves one past its turn, and each of `cells` names as its source the last
   * record's reference, or, where no room frame made that record, its synthesized source. One
   * document a unit, which only the transaction that writes the unit's row writes. A plain unit's
   * render naming the room its row is in keeps the row's epoch ({@link Departed}): a render naming
   * another room than the one the unit last rendered in, or the unit's first, states the last
   * record's reference where its frame arrives the row, and none where it does not (an insert, an
   * edit after a move no frame made); one in the same room keeps the epoch it held.
   */
  async render(
    { table, rowId, unit, room }: Pick<RoomUnit, "table" | "rowId" | "unit" | "room">,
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
    for (const { frame } of records)
      if (frame !== undefined)
        marks.take(frame.scope, frame.reference.author, frame.reference.turn);
    const sources = held === null ? [] : Room.#sources(held.sources);
    const named = new Map((held?.cells ?? []).map(({ cell, source }) => [cell, sources[source]]));
    const source =
      last.frame?.reference ??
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
    const moved = unit === "" && room !== undefined && held?.room !== room;
    const arrival = last.frame?.arrives === true ? last.frame.reference : undefined;
    const epoch = moved
      ? arrival === undefined
        ? undefined
        : Writer.encode((out) => arrival.encode(out), REFERENCE).slice().buffer
      : held?.epoch;
    const placed = room ?? held?.room;
    const row = {
      table,
      rowId,
      unit,
      ...(placed === undefined ? {} : { room: placed }),
      ...(epoch === undefined ? {} : { epoch }),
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
      ...records.flatMap(({ frame }) => (frame === undefined ? [] : [frame.reference])),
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

  /** {@link Ranked}: the fold units of `rows`, each with its marks and its cells' sources, and the
   * plain unit with the row's epoch ({@link Departed}). */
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
        units: units.map(({ unit, marks, sources, cells, epoch }) => ({
          unit,
          marks,
          sources,
          cells,
          ...(epoch === undefined ? {} : { epoch }),
        })),
      });
    }
    return out;
  }

  /** {@link Ranked} */
  static framed(this: void, { room, bytes }: { room: string; bytes: ArrayBuffer }): ArrayBuffer {
    return Writer.encode((out) => {
      encodeScope(out, decodeNamed(room));
      out.raw(new Uint8Array(bytes));
    }).slice().buffer;
  }

  static frame(this: void, bytes: ArrayBuffer, arrives: boolean): RenderedFrame {
    const input = new Reader(new Uint8Array(bytes));
    const scope = decodeScope(input);
    const reference = Reference.decode(input);
    input.finish();
    return { scope, reference, arrives };
  }

  /** A cell's key: its table, row and name. */
  static cell(this: void, { table, rowId, cell }: Cell): string {
    return `${table}\u0000${rowId}\u0000${cell}`;
  }

  /** A frame's digest, what its author's device key signs: `sync/room-frame` over the room's id
   * and the header, as `crates/remote/src/link/room/wired.rs` builds it ({@link RoomLaw}). */
  static digest(this: void, room: string, header: Uint8Array): Uint8Array {
    return new Hasher(Domain.ROOM_FRAME).text(room).bytes(header).finish();
  }

  static #sources(this: void, bytes: ArrayBuffer): Uint8Array[] {
    const input = new Reader(new Uint8Array(bytes));
    return Array.from({ length: input.count() }, () => input.take(REFERENCE).slice());
  }

  async #verify({ room, header, signature }: RoomFrame): Promise<Verified | undefined> {
    if (signature.byteLength !== SIGNATURE) return undefined;
    const bytes = new Uint8Array(header);
    const digest = Room.digest(room, bytes);
    let decoded: Header;
    try {
      decoded = Header.decode(bytes, digest);
    } catch {
      // A header that does not decode verifies nothing.
      return undefined;
    }
    const signer = await this.#key(room, decoded);
    const ed25519 = { name: "Ed25519" } as const;
    if (
      signer === null ||
      Rank.eras(signer.era, decoded.era) !== 0 ||
      !(await crypto.subtle.verify(ed25519, signer.key, signature, digest.slice()))
    )
      return undefined;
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

  /** The device key the room's logs give a header's author ({@link RoomLaw}), imported once a call,
   * and the era the log states at the header's anchor ({@link Ranked}); none where they give none. */
  async #key(
    room: string,
    { author, anchor, log }: Header,
  ): Promise<{ key: CryptoKey; era: Era } | null> {
    const name = `${room}\u0000${anchor}\u0000${Hex.encode(log)}\u0000${author.account}\u0000${author.device}`;
    const cached = this.#keys.get(name);
    if (cached !== undefined) return cached;
    const found = await this.#device(room, author, anchor, Hex.encode(log));
    let signer: { key: CryptoKey; era: Era } | null = null;
    if (found !== undefined)
      try {
        const key = await crypto.subtle.importKey(
          "raw",
          found.key.slice(),
          { name: "Ed25519" },
          false,
          ["verify"],
        );
        signer = { key, era: found.era };
      } catch {
        // A key that is no point on the curve verifies nothing.
        signer = null;
      }
    this.#keys.set(name, signer);
    return signer;
  }

  /**
   * {@link RoomLaw}: the key of `author`, `(account place, device place)`, on the audience log of
   * `room` whose entry ending its first `anchor` entries is `log`: the account the audience entry
   * at the account place admits, at or before the anchor, and the device its account log's entry
   * at the device place seats. The logs are append-only, so a key a later `Add` replaced, a
   * `Remove` removed or a restore listed again still verifies the frames it signed (sync/keys.yaml,
   * Slot). Reads one entry of each log and the room's roots, whatever the logs' lengths, and the
   * era there.
   */
  async #device(
    room: string,
    author: Author,
    anchor: number,
    log: string,
  ): Promise<{ key: Uint8Array; era: Era } | undefined> {
    if (author.account < 1 || author.device < 1 || author.account > anchor) return undefined;
    if (decodeNamed(room).kind === "account")
      return await this.#accounted(room, author, anchor, log);
    for await (const audience of this.ctx.db
      .query("keyrings")
      .withIndex("by_row", (q) => q.eq("row", room))) {
      if (audience.user !== undefined || anchor > audience.length) continue;
      const tip = await this.#entry(audience._id, anchor - 1);
      if (
        tip === undefined ||
        Hex.encode(new Hasher(Domain.SEAL_ENTRY).fixed(tip).finish()) !== log
      )
        continue;
      const admitted = Room.#op(await this.#entry(audience._id, author.account - 1));
      const account =
        (admitted?.op === "root" || admitted?.op === "add") && admitted.member.kind === "account"
          ? admitted.member.key
          : admitted?.op === "invited"
            ? admitted.member
            : undefined;
      if (account === undefined) return undefined;
      const head = await this.ctx.db
        .query("keyrings")
        .withIndex("by_root", (q) => q.eq("root", Hex.encode(account)))
        .unique();
      if (head?.user === undefined) return undefined;
      const key = Room.#seated(await this.#entry(head._id, author.device - 1));
      return key === undefined ? undefined : { key, era: await this.#era(audience, anchor) };
    }
    return undefined;
  }

  /**
   * {@link ScopeLaw}: the key of `author`, `(device place, 1)`, on the account log whose root `room`
   * names and whose entry ending its first `anchor` entries is `log`: the device its entry at the
   * device place seats, read as an audience's member device is, and the era the log states there.
   */
  async #accounted(
    room: string,
    author: Author,
    anchor: number,
    log: string,
  ): Promise<{ key: Uint8Array; era: Era } | undefined> {
    if (author.device !== 1) return undefined;
    const head = await this.ctx.db
      .query("keyrings")
      .withIndex("by_root", (q) => q.eq("root", room))
      .unique();
    if (head?.user === undefined || anchor > head.length) return undefined;
    const tip = await this.#entry(head._id, anchor - 1);
    if (tip === undefined || Hex.encode(new Hasher(Domain.SEAL_ENTRY).fixed(tip).finish()) !== log)
      return undefined;
    const key = Room.#seated(await this.#entry(head._id, author.account - 1));
    return key === undefined ? undefined : { key, era: await this.#era(head, anchor) };
  }

  /**
   * {@link Ranked}: the era the audience log `audience` states at `anchor`: the successions its
   * `Succeeds` states, which its root was admitted only one past its predecessor's
   * ({@link Succeeded}), and the `Remove`s among its first `anchor` entries, a staged one counted
   * once its generation's `Key` names its run ({@link Staged}). Reads the log's second entry and its
   * `Remove`s before the anchor, never its other entries.
   */
  async #era(audience: Doc<"keyrings">, anchor: number): Promise<Era> {
    const stated =
      audience.succeeds === undefined ? undefined : Room.#op(await this.#entry(audience._id, 1));
    const successions = stated?.op === "succeeds" ? stated.successions : 0;
    let removals = 0;
    const runs = new Map<string, number | undefined>();
    for await (const entry of this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_removed_and_at", (q) =>
        q.eq("keyring", audience._id).eq("removed", true).lt("at", anchor),
      )) {
      const { staged } = entry;
      if (staged !== undefined) {
        if (!runs.has(staged))
          runs.set(
            staged,
            (
              await this.ctx.db
                .query("entries")
                .withIndex("by_keyring_and_key", (q) =>
                  q.eq("keyring", audience._id).eq("key", staged),
                )
                .first()
            )?.run,
          );
        if (runs.get(staged) !== entry.run) continue;
      }
      removals += 1;
    }
    return { successions, removals };
  }

  async #entry(keyring: Id<"keyrings">, at: number): Promise<Uint8Array | undefined> {
    const row = await this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_at", (q) => q.eq("keyring", keyring).eq("at", at))
      .unique();
    return row === null ? undefined : new Uint8Array(row.bytes);
  }

  /** The device key an account log's entry seats, which a later `Add`, `Remove` or restore leaves
   * verifying what it signed (sync/keys.yaml, Slot); none for an entry that seats no device. */
  static #seated(this: void, bytes: Uint8Array | undefined): Uint8Array | undefined {
    const seated = Room.#op(bytes);
    return (seated?.op === "root" || seated?.op === "add") && seated.member.kind === "device"
      ? seated.member.key
      : seated?.op === "reset"
        ? seated.keep
        : seated?.op === "approved"
          ? seated.member
          : undefined;
  }

  /** An entry's op; none for bytes that are no entry, which the component stores none of. */
  static #op(this: void, bytes: Uint8Array | undefined): Op | undefined {
    if (bytes === undefined) return undefined;
    try {
      return readEntry(new Reader(bytes)).body.op;
    } catch {
      // Bytes that do not decode seat no member.
      return undefined;
    }
  }
}
