import { ConvexError, type Infer, v } from "convex/values";

import { compare } from "../lib/compare";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { hostedError } from "../lib/error";
import { Reader } from "../lib/reader";
import { Writer } from "../lib/writer";
import { Header } from "../sequence/room/header";
import { Marks } from "../sequence/room/marks";
import { Reference } from "../sequence/room/reference";
import { Replicas } from "./sequenced/replicas";
import type { MutationCtx, QueryCtx } from "./server";
import type { Ranked, Superseded as SupersededLaw } from "../../../../docs/spec/sync/peers.yaml";
import type { Audience } from "../../../../docs/spec/fields/sealed.yaml";

/**
 * A room frame a record's push carries ({@link Ranked}): its room's keyring root (64 hex), the
 * header's order fields as `Header.encode` writes them, and its author's device key's Ed25519
 * signature of the frame's digest (`Room.digest`). A frame keeps the room's id, its audience row,
 * where the deployment holds the root's keyring.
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
    /** The rows the run read, `table\0rowId`, which a claim's cells must not be among. */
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
   * cell: the claimed header verifies under its writer's directory key, its record is above its
   * writer's `readyThrough`, and the claimant wrote the cell and read none of the claimed rows.
   */
  async claim(
    by: { writer: string; counter: number },
    claims: readonly RoomClaim[],
    wrote: ReadonlySet<string>,
    read: ReadonlySet<string>,
  ): Promise<number> {
    let standing = 0;
    for (const { writer, counter, frame, cells } of claims) {
      if (cells.some(({ table, rowId }) => read.has(`${table}\u0000${rowId}`))) continue;
      const verified = await this.#verify(writer, frame);
      if (verified === undefined) continue;
      const admission = await Replicas.row(this.ctx.db, writer);
      if (admission !== null && counter <= admission.readyThrough) continue;
      for (const cell of cells) {
        if (!wrote.has(Room.cell(cell))) continue;
        await this.ctx.db.insert("superseded", { digest: verified.digest, ...cell, ...by });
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
   * {@link Audience}: refuses a record whose sealed write carries an envelope sealed to a keyring
   * other than the one its row's audience, as its run leaves it, roots now, `EMBEDDED_REJECTED`
   * `moved`. The envelope names its keyring only by its sender handle, so the keyring is the one
   * whose filed sender records the handle names: a handle of the current root's, or of none filed
   * yet, admits; one of other keyrings' alone refuses. What a device states never decides it.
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
      if (named.length > 0 && !named.some(({ keyring }) => keyring === current._id))
        throw new ConvexError({
          code: "EMBEDDED_REJECTED",
          reason: "moved",
          message: "A sealed write's envelope is sealed to an audience its row no longer has.",
        });
    }
  }

  /**
   * {@link Ranked}: the render of `unit` took in the record `reference` names: its author's mark
   * moves one past its turn, and each of `cells` names it as its source. One document a unit, which
   * only the transaction that writes the unit's row writes.
   */
  async take(
    { table, rowId, unit }: Pick<RoomUnit, "table" | "rowId" | "unit">,
    reference: Reference,
    cells: readonly string[],
  ): Promise<void> {
    const held = await this.ctx.db
      .query("roomUnits")
      .withIndex("by_unit", (q) => q.eq("table", table).eq("rowId", rowId).eq("unit", unit))
      .unique();
    const marks =
      held === null ? new Marks() : Marks.decode(new Reader(new Uint8Array(held.marks)));
    marks.take(reference.author, reference.turn);
    const sources = held === null ? [] : Room.#sources(held.sources);
    const named = new Map((held?.cells ?? []).map(({ cell, source }) => [cell, sources[source]]));
    const bytes = Writer.encode((out) => reference.encode(out), REFERENCE);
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
      marks: Writer.encode((out) => marks.encode(out)).buffer,
      sources: Writer.encode((out) => {
        out.count(kept.length);
        for (const source of kept) out.raw(source);
      }).buffer,
      cells: cellsOut,
    };
    if (held === null) await this.ctx.db.insert("roomUnits", row);
    else await this.ctx.db.replace("roomUnits", held._id, row);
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

  /** A frame's digest, what its author's device key signs: `sync/room-frame` over the room's
   * keyring root and the header, as `crates/kernel/src/rooms.rs` builds it; none for a root that
   * is not 32 bytes. */
  static digest(this: void, root: string, header: Uint8Array): Uint8Array | undefined {
    const bytes = Hex.decode(root);
    return bytes?.length === 32
      ? new Hasher(Domain.ROOM_FRAME).fixed(bytes).bytes(header).finish()
      : undefined;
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
    if (digest === undefined) return undefined;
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
    const keyring = await this.ctx.db
      .query("keyrings")
      .withIndex("by_root", (q) => q.eq("root", room))
      .first();
    return {
      room: keyring?.row ?? room,
      header: decoded,
      digest: Hex.encode(digest),
      reference,
      bytes: Writer.encode((out) => reference.encode(out), REFERENCE).buffer,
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
