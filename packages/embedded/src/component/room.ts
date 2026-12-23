import { ConvexError, type Infer, v } from "convex/values";

import { Cells } from "../lib/cells";
import { Rows } from "../lib/rows";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { hostedError } from "../lib/error";
import { Reader } from "../lib/reader";
import { Writer } from "../lib/writer";
import { Rank as Held } from "../sequence/chunk/rank";
import { Header } from "../sequence/room/header";
import { type Era, Rank } from "../sequence/room/rank";
import { Reference } from "../sequence/room/reference";
import { decodeNamed, decodeScope, encodeScope, type Scope } from "../sequence/room/scope";
import { Ancestry, type Move } from "./sequenced/ancestry";
import { Replicas } from "./sequenced/replicas";
import type { Signer } from "./sequenced/admissions";
import { type Framed, Frames } from "./frames";
import { type Found, type Named, Signers } from "./signers";
import { internal } from "./_generated/api";
import { REFERENCE, UnitRow } from "./unitrow";
import type { Taken } from "./chunked/fold";
import type { MutationCtx } from "./server";
import {
  EMBEDDED,
  Embedded,
  heldFields,
  type Placement,
  type Unit,
  type Written,
} from "../schema/embedded";
import { DocumentSize } from "../lib/size";
import type { Ranged } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type {
  Departed,
  Moved,
  Ranked,
  Room as RoomLaw,
  Superseded as SupersededLaw,
} from "../../../../docs/spec/sync/peers.yaml";
import type { Audience } from "../../../../docs/spec/fields/sealed.yaml";

/** {@link Ranked}, {@link Departed} */
export const roomFrameValidator = () =>
  v.object({
    room: v.string(),
    header: v.bytes(),
    signature: v.bytes(),
    arrivals: v.optional(v.array(v.object({ table: v.string(), rowId: v.string() }))),
  });
export type RoomFrame = Infer<ReturnType<typeof roomFrameValidator>>;

export const cellValidator = () =>
  v.object({ table: v.string(), rowId: v.string(), cell: v.string() });
export type Cell = Infer<ReturnType<typeof cellValidator>>;

/** {@link SupersededLaw} */
export const roomClaimValidator = () =>
  v.object({
    writer: v.string(),
    counter: v.number(),
    frame: roomFrameValidator(),
    cells: v.array(cellValidator()),
  });
export type RoomClaim = Infer<ReturnType<typeof roomClaimValidator>>;

/** {@link Ranked} */
export const roomUnitValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    unit: v.string(),
    room: v.optional(v.string()),
    cells: v.array(v.string()),
    ...heldFields(),
  });
export type RoomUnit = Infer<ReturnType<typeof roomUnitValidator>>;

/** {@link Audience}; docs/spec/fields/sealed.yaml, Envelope */
export const sealedHandleValidator = () =>
  v.object({ table: v.string(), row: v.string(), handle: v.string() });
export type SealedHandle = Infer<ReturnType<typeof sealedHandleValidator>>;

/** {@link Ranked} */
export const roomPushValidator = () =>
  v.object({
    frames: v.optional(v.array(roomFrameValidator())),
    claims: v.optional(v.array(roomClaimValidator())),
    units: v.optional(v.array(roomUnitValidator())),
    sealed: v.optional(v.array(sealedHandleValidator())),
    /** {@link SupersededLaw} */
    read: v.optional(v.array(v.object({ table: v.string(), id: v.string(), cell: v.string() }))),
    /** {@link SupersededLaw} */
    plain: v.optional(v.literal(true)),
  });
export type RoomPush = Infer<ReturnType<typeof roomPushValidator>>;

/** {@link Ranked}, {@link Moved} */
interface Push {
  readonly writer: string;
  readonly counter: number;
  readonly moved?: Move | undefined;
}

/** {@link RoomLaw} */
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

const SIGNATURE = 64;

/** {@link Ranked}, {@link SupersededLaw}, {@link RoomLaw} */
export class Room {
  readonly #keys = new Map<string, { key: CryptoKey; raw: Uint8Array; era: Era } | null>();
  /** {@link Ranked} */
  #signer: { readonly known: Signer | undefined; readonly found?: Signer } = { known: undefined };
  readonly #frames: Frames;
  /** {@link Ranked} */
  readonly #units = new Cells<Written>();
  /** {@link Ranked} */
  readonly #held = new Rows<{ units: readonly Unit[]; placed: ArrayBuffer | undefined }>();

  constructor(private readonly ctx: MutationCtx) {
    this.#frames = new Frames(ctx.db);
  }

  /** {@link Ranked} */
  holds(
    table: string,
    rowId: string,
    units: readonly Unit[],
    placed: ArrayBuffer | undefined,
  ): void {
    this.#held.set(table, rowId, { units, placed });
  }

  /** {@link Ranked} */
  #stored(
    table: string,
    rowId: string,
    unit: string,
  ): { unit: Unit | null; room: ArrayBuffer | undefined } {
    const held = this.#held.get(table, rowId);
    if (held === undefined)
      throw hostedError(
        "EMBEDDED_INVARIANT",
        "a room unit renders over a row its call does not hold",
      );
    return { unit: held.units.find((each) => each.unit === unit) ?? null, room: held.placed };
  }

  /** {@link Ranked} */
  get written(): Written[] {
    return [...this.#units.entries()].map(([, , , written]) => written);
  }

  /** {@link Ranged} */
  adds(table: string, rowId: string, written: readonly Placement[]): number {
    const { units = [], placed } = this.#held.get(table, rowId) ?? {};
    const size = (embedded: Embedded) => DocumentSize.value({ [EMBEDDED]: embedded.value });
    const held = Embedded.decode({}).housed(
      units.length === 0 ? undefined : Embedded.encode(units),
      placed,
    );
    return Math.max(0, size(held.placing(written)) - size(held));
  }

  /** {@link Ranked} */
  get signer(): Signer | undefined {
    return this.#signer.found;
  }

  /** {@link Ranked} */
  async admit(
    record: Push,
    frames: readonly RoomFrame[],
    signer: Signer | undefined,
  ): Promise<Verified[]> {
    const { writer, counter } = record;
    this.#signer = { known: signer };
    const out: Verified[] = [];
    const known = new Map<string, Framed>();
    const filed = new Set<string>();
    for (const frame of frames) {
      const verified = await this.#verify(frame);
      if (
        verified === undefined ||
        verified.header.malformed ||
        !(
          (Hex.encode(verified.header.writer) === writer &&
            verified.header.counter === BigInt(counter)) ||
          (await this.#moved(record, verified.header))
        )
      )
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "A room frame's header names another record, or its author's device key did not sign it.",
        );
      if (!filed.has(verified.digest))
        await this.ctx.db.insert("roomRecords", {
          writer,
          counter,
          room: verified.room,
          digest: verified.digest,
          reference: verified.bytes,
        });
      filed.add(verified.digest);
      known.set(verified.room, Frames.decode(verified.bytes));
      out.push(verified);
    }
    if (frames.length > 0) this.#frames.know(writer, counter, known);
    return out;
  }

  /** {@link SupersededLaw} */
  async claim(
    by: { writer: string; counter: number },
    claims: readonly RoomClaim[],
    wrote: Cells,
    read: Cells,
    inserted: ReadonlySet<string | null>,
  ): Promise<number> {
    const blind = ({ table, rowId, cell }: Cell) =>
      !read.has(table, rowId, cell) && !read.has(table, rowId, "");
    let standing = await this.#taken(by, wrote, blind, inserted);
    for (const claim of claims) {
      const digest = await this.#claimed(claim);
      if (digest === undefined) continue;
      const stands = claim.cells.every(blind);
      for (const cell of claim.cells) {
        const row = { digest, ...cell, claimed: claim.writer, at: claim.counter };
        if (stands && wrote.has(cell.table, cell.rowId, cell.cell))
          standing += await this.#stand(row, by);
        else await this.ctx.db.insert("claims", { state: "passed", ...row, writer: by.writer });
      }
    }
    return standing;
  }

  /** {@link SupersededLaw} */
  async pass(writer: string, claims: readonly RoomClaim[]): Promise<void> {
    for (const claim of claims) {
      const digest = await this.#claimed(claim);
      if (digest === undefined) continue;
      for (const cell of claim.cells)
        await this.ctx.db.insert("claims", {
          state: "passed",
          digest,
          ...cell,
          writer,
          claimed: claim.writer,
          at: claim.counter,
        });
    }
  }

  /** {@link SupersededLaw} */
  async #claimed({ writer, counter, frame }: RoomClaim): Promise<string | undefined> {
    const verified = await this.#verify(frame);
    if (
      verified === undefined ||
      Hex.encode(verified.header.writer) !== writer ||
      verified.header.counter !== BigInt(counter)
    )
      return undefined;
    const admission = await Replicas.row(this.ctx.db, writer);
    if (admission !== null && counter <= (admission.readyThrough ?? -1)) return undefined;
    return verified.digest;
  }

  /** {@link SupersededLaw} */
  async #taken(
    by: { writer: string; counter: number },
    wrote: Cells,
    blind: (cell: Cell) => boolean,
    inserted: ReadonlySet<string | null>,
  ): Promise<number> {
    let standing = 0;
    for (const [table, rowId, cell] of wrote.entries()) {
      if (inserted.has(rowId) || !blind({ table, rowId, cell })) continue;
      const rows = await this.ctx.db
        .query("claims")
        .withIndex("by_state_and_writer", (q) =>
          q
            .eq("state", "passed")
            .eq("writer", by.writer)
            .eq("table", table)
            .eq("rowId", rowId)
            .eq("cell", cell),
        )
        .collect();
      for (const { _id, digest, claimed, at } of rows) {
        await this.ctx.db.delete("claims", _id);
        standing += await this.#stand({ digest, table, rowId, cell, claimed, at }, by);
      }
    }
    return standing;
  }

  /** {@link SupersededLaw} */
  async #stand(
    row: Cell & { digest: string; claimed: string; at: number },
    by: { writer: string; counter: number },
  ): Promise<number> {
    const held = await this.ctx.db
      .query("claims")
      .withIndex("by_digest_and_cell_and_state", (q) =>
        q
          .eq("digest", row.digest)
          .eq("table", row.table)
          .eq("rowId", row.rowId)
          .eq("cell", row.cell)
          .eq("state", "superseded"),
      )
      .first();
    if (held !== null) return 0;
    await this.ctx.db.insert("claims", { state: "superseded", ...row, ...by });
    return 1;
  }

  /** {@link SupersededLaw} */
  async supersede(
    frames: readonly Verified[],
    cells: readonly Cell[],
    plain: boolean,
  ): Promise<void> {
    const claimed = new Cells();
    const rows = [];
    for (const { digest } of frames)
      for (const row of await this.ctx.db
        .query("claims")
        .withIndex("by_digest_and_cell_and_state", (q) => q.eq("digest", digest))
        .collect()) {
        if (row.state === "superseded") claimed.add(row.table, row.rowId, row.cell);
        rows.push(row._id);
      }
    if (
      plain &&
      frames.every(({ header }) => !header.whole) &&
      cells.length > 0 &&
      claimed.size > 0 &&
      cells.every(({ table, rowId, cell }) => claimed.has(table, rowId, cell))
    )
      throw new ConvexError({
        code: "EMBEDDED_REJECTED",
        reason: "superseded",
        message: "A later record of another member overwrote every cell this room record writes.",
      });
    for (const id of rows) await this.ctx.db.delete("claims", id);
  }

  /** {@link SupersededLaw} */
  async release(writer: string, counter: number): Promise<number> {
    const rows = await this.ctx.db
      .query("claims")
      .withIndex("by_claimed", (q) => q.eq("claimed", writer).eq("at", counter))
      .collect();
    for (const { _id } of rows) await this.ctx.db.delete("claims", _id);
    return rows.filter(({ state }) => state === "superseded").length;
  }

  /** {@link Audience}; docs/spec/sync/keys.yaml, Ordered */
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

  /** {@link Moved} */
  async #moved(
    { writer, counter, moved }: Push,
    header: { readonly writer: Uint8Array; readonly counter: bigint },
  ): Promise<boolean> {
    const move = moved ?? (await Ancestry.moved(this.ctx.db, writer));
    return (
      move !== undefined &&
      header.counter === BigInt(move.from + counter) &&
      Hex.encode(header.writer) === move.succeeds
    );
  }

  /** {@link Ranked} */
  async references(taken: readonly Taken[], room: string): Promise<Rendered[]> {
    const scope = decodeNamed(room);
    const out: Rendered[] = [];
    for (const { writer, counter, reference: handed } of taken) {
      const reference =
        handed === undefined
          ? (await this.#frames.framed(writer, counter)).get(room)?.reference
          : Frames.decode(handed).reference;
      out.push({
        writer,
        counter,
        ...(reference === undefined ? {} : { frame: { scope, reference, arrives: false } }),
      });
    }
    return out;
  }

  /** {@link Ranked} */
  async ranks(
    writer: string,
    counters: readonly number[],
    room: string,
  ): Promise<Map<number, { rank: Held; bytes: ArrayBuffer }>> {
    return await this.#frames.ranks(writer, counters, room);
  }

  /** {@link Ranked} */
  async folded(
    { table, rowId, name }: { table: string; rowId: string; name: string },
    taken: readonly Taken[],
    room: string,
  ): Promise<void> {
    if (taken.length > 0)
      await this.render({ table, rowId, unit: name }, await this.references(taken, room), [name]);
  }

  /** {@link Ranked}, {@link Departed} */
  async render(
    { table, rowId, unit, room }: Pick<RoomUnit, "table" | "rowId" | "unit" | "room">,
    records: readonly Rendered[],
    cells: readonly string[],
  ): Promise<void> {
    if (records.length === 0) return;
    const { unit: held, room: was } =
      this.#units.get(table, rowId, unit) ?? this.#stored(table, rowId, unit);
    this.#units.set(table, rowId, unit, {
      table,
      rowId,
      ...new UnitRow({
        unit,
        ...(room === undefined ? {} : { room: UnitRow.room(room) }),
      }).unit(held, was, records, cells),
    });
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

  /** {@link RoomLaw} */
  static digest(this: void, room: string, header: Uint8Array): Uint8Array {
    return new Hasher(Domain.ROOM_FRAME).text(room).bytes(header).finish();
  }

  async #verify({ room, header, signature }: RoomFrame): Promise<Verified | undefined> {
    if (signature.byteLength !== SIGNATURE) return undefined;
    const read = Room.read(room, header);
    if (read === undefined) return undefined;
    const signer = await this.#key(room, read.header);
    const ed25519 = { name: "Ed25519" } as const;
    if (
      signer === null ||
      Rank.eras(signer.era, read.header.era) !== 0 ||
      !read.header.written(signer.raw) ||
      !(await crypto.subtle.verify(ed25519, signer.key, signature, read.digest.slice()))
    )
      return undefined;
    return { ...read, room, digest: Hex.encode(read.digest) };
  }

  /** {@link Ranked}, {@link RoomLaw} */
  static read(
    this: void,
    room: string,
    header: ArrayBuffer,
  ): { header: Header; digest: Uint8Array; reference: Reference; bytes: ArrayBuffer } | undefined {
    const digest = Room.digest(room, new Uint8Array(header));
    let decoded: Header;
    try {
      decoded = Header.decode(new Uint8Array(header), digest);
    } catch {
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
      header: decoded,
      digest,
      reference,
      bytes: Writer.encode((out) => reference.encode(out), REFERENCE).slice().buffer,
    };
  }

  /** {@link RoomLaw}, {@link Ranked} */
  async #key(
    room: string,
    header: Header,
  ): Promise<{ key: CryptoKey; raw: Uint8Array; era: Era } | null> {
    const named = Room.#named(room, header);
    const name = Room.#name(named);
    const cached = this.#keys.get(name);
    if (cached !== undefined) return cached;
    const { known } = this.#signer;
    const held = known !== undefined && Room.#names(known, named) ? known : undefined;
    const found =
      held === undefined
        ? await this.#find(named)
        : { key: new Uint8Array(held.key), era: held.era };
    if (held === undefined && found !== undefined)
      this.#signer = {
        known,
        found: { ...named, key: found.key.slice().buffer, era: found.era },
      };
    let signer: { key: CryptoKey; raw: Uint8Array; era: Era } | null = null;
    if (found !== undefined)
      try {
        const key = await crypto.subtle.importKey(
          "raw",
          found.key.slice(),
          { name: "Ed25519" },
          false,
          ["verify"],
        );
        signer = { key, raw: found.key.slice(), era: found.era };
      } catch {
        // {@link RoomLaw}
        signer = null;
      }
    this.#keys.set(name, signer);
    return signer;
  }

  /** {@link RoomLaw}; docs/spec/fields/log.yaml, Snapshot */
  async #find(named: Named): Promise<Found | undefined> {
    const { ctx } = this;
    const stale = await ctx.runQuery(
      internal.fields.snapshot,
      { signers: [named] },
      { useStaleSnapshot: true },
    );
    if (stale.at < ctx.meta.getSnapshotTs()) return await new Signers(ctx).find(named);
    const [found] = stale.signers;
    return found === undefined || found === null
      ? undefined
      : { key: new Uint8Array(found.key), era: found.era };
  }

  static #named(this: void, room: string, { author, anchor, log }: Header): Named {
    return { room, anchor, log: Hex.encode(log), account: author.account, device: author.device };
  }

  static #name(this: void, { room, anchor, log, account, device }: Named): string {
    return `${room}\u0000${anchor}\u0000${log}\u0000${account}\u0000${device}`;
  }

  /** {@link Ranked} */
  static #names(
    this: void,
    signer: Signer,
    named: Pick<Signer, "room" | "anchor" | "log" | "account" | "device">,
  ): boolean {
    return (
      signer.room === named.room &&
      signer.anchor === named.anchor &&
      signer.log === named.log &&
      signer.account === named.account &&
      signer.device === named.device
    );
  }
}
