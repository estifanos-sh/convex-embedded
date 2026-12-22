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
import { type Framed, Frames } from "./frames";
import type { Taken } from "./chunked/fold";
import type { Doc, Id, MutationCtx } from "./server";
import { type Unit, unitValidator, type Written } from "../schema/embedded";
import type {
  Departed,
  Ranked,
  Room as RoomLaw,
  Scope as ScopeLaw,
  Superseded as SupersededLaw,
} from "../../../../docs/spec/sync/peers.yaml";
import type { Audience } from "../../../../docs/spec/fields/sealed.yaml";
import type { Staged, Succeeded } from "../../../../docs/spec/sync/keys.yaml";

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
    /** {@link Ranked} */
    holds: v.optional(v.array(unitValidator())),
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
    read: v.optional(v.array(v.string())),
    /** {@link SupersededLaw} */
    plain: v.optional(v.literal(true)),
  });
export type RoomPush = Infer<ReturnType<typeof roomPushValidator>>;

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
const REFERENCE = 60;

/** {@link Ranked}, {@link SupersededLaw}, {@link RoomLaw} */
export class Room {
  readonly #keys = new Map<string, { key: CryptoKey; era: Era } | null>();
  readonly #frames: Frames;
  /** {@link Ranked} */
  readonly #units = new Map<string, Written>();
  /** {@link Ranked} */
  readonly #held = new Map<string, readonly Unit[]>();

  constructor(private readonly ctx: MutationCtx) {
    this.#frames = new Frames(ctx.db);
  }

  /** {@link Ranked} */
  holds(table: string, rowId: string, units: readonly Unit[]): void {
    this.#held.set(`${table}\u0000${rowId}`, units);
  }

  /** {@link Ranked} */
  #stored(table: string, rowId: string, unit: string): Unit | null {
    const units = this.#held.get(`${table}\u0000${rowId}`);
    if (units === undefined)
      throw hostedError(
        "EMBEDDED_INVARIANT",
        "a room unit renders over a row its call does not hold",
      );
    return units.find((each) => each.unit === unit) ?? null;
  }

  /** {@link Ranked} */
  get written(): Written[] {
    return [...this.#units.values()];
  }

  /** {@link Ranked} */
  async admit(writer: string, counter: number, frames: readonly RoomFrame[]): Promise<Verified[]> {
    const out: Verified[] = [];
    const known = new Map<string, Framed>();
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
      for (const { room, reference } of [
        ...held,
        { room: verified.room, reference: verified.bytes },
      ])
        known.set(room, Frames.decode(reference));
      out.push(verified);
    }
    if (frames.length > 0) this.#frames.know(writer, counter, known);
    return out;
  }

  /** {@link SupersededLaw} */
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

  /** {@link SupersededLaw} */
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
    if (admission !== null && counter <= admission.readyThrough) return undefined;
    return verified.digest;
  }

  /** {@link SupersededLaw} */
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

  /** {@link SupersededLaw} */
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

  /** {@link SupersededLaw} */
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
      frames.every(({ header }) => !header.whole) &&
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

  /** {@link SupersededLaw} */
  async release(writer: string, counter: number): Promise<number> {
    const rows = await this.ctx.db
      .query("superseded")
      .withIndex("by_claimed", (q) => q.eq("claimed", writer).eq("at", counter))
      .collect();
    for (const { _id } of rows) await this.ctx.db.delete("superseded", _id);
    for (const { _id } of await this.ctx.db
      .query("passed")
      .withIndex("by_claimed", (q) => q.eq("claimed", writer).eq("at", counter))
      .collect())
      await this.ctx.db.delete("passed", _id);
    return rows.length;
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
    const key = `${table}\u0000${rowId}\u0000${unit}`;
    const held = this.#units.get(key)?.unit ?? this.#stored(table, rowId, unit);
    this.#units.set(key, {
      table,
      rowId,
      unit: Room.unit({ table, rowId, unit, room }, held, records, cells),
    });
  }

  /** {@link Ranked} */
  static unit(
    this: void,
    { table, rowId, unit, room }: Pick<RoomUnit, "table" | "rowId" | "unit" | "room">,
    held: Unit | null,
    records: readonly Rendered[],
    cells: readonly string[],
  ): Unit {
    const last = records.at(-1) ?? {};
    const marks =
      held !== null && records.every(({ frame }) => frame === undefined)
        ? held.marks
        : Room.#marked(held, records);
    const sources = held === null ? [] : Room.#sources(held.sources);
    const named = new Map((held?.cells ?? []).map(({ cell, source }) => [cell, sources[source]]));
    const source =
      last.frame?.reference ??
      Room.#synthesized({ table, rowId, unit }, last, held, sources, named, cells, records);
    const bytes = Writer.encode((out) => source.encode(out), REFERENCE);
    for (const cell of cells) named.set(cell, bytes);
    const kept: Uint8Array[] = [];
    const indexed = new Map<Uint8Array, number>();
    const cellsOut: { cell: string; source: number }[] = [];
    for (const [cell, source] of named) {
      if (source === undefined) continue;
      let index = indexed.get(source);
      if (index === undefined) {
        index = kept.findIndex(
          (other) =>
            other.length === source.length && other.every((byte, at) => byte === source[at]),
        );
        if (index < 0) index = kept.push(source) - 1;
        indexed.set(source, index);
      }
      cellsOut.push({ cell, source: index });
    }
    cellsOut.sort((a, b) => compare(a.cell, b.cell));
    const moved = unit === "" && room !== undefined && held?.room !== room;
    const arrival = last.frame?.arrives === true ? last.frame.reference : undefined;
    const epoch = moved
      ? arrival === undefined
        ? undefined
        : Writer.encode((out) => arrival.encode(out), REFERENCE).slice().buffer
      : held?.epoch;
    const placed = room ?? held?.room;
    return {
      unit,
      ...(placed === undefined ? {} : { room: placed }),
      ...(epoch === undefined ? {} : { epoch }),
      marks,
      sources: Writer.encode((out) => {
        out.count(kept.length);
        for (const source of kept) out.raw(source);
      }).slice().buffer,
      cells: cellsOut,
    };
  }

  /** {@link Ranked} */
  static #marked(this: void, held: Unit | null, records: readonly Rendered[]): ArrayBuffer {
    const marks =
      held === null ? new Marks() : Marks.decode(new Reader(new Uint8Array(held.marks)));
    for (const { frame } of records)
      if (frame !== undefined)
        marks.take(frame.scope, frame.reference.author, frame.reference.turn);
    return Writer.encode((out) => marks.encode(out)).slice().buffer;
  }

  /** {@link Ranked} */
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
    const decoded = new Map(sources.map((bytes) => [bytes, Reference.decode(new Reader(bytes))]));
    let era: Era = { successions: 0, removals: 0 };
    for (const { era: seen } of decoded.values()) if (Rank.eras(seen, era) > 0) era = seen;
    for (const { frame } of records)
      if (frame !== undefined && Rank.eras(frame.reference.era, era) > 0) era = frame.reference.era;
    let depth = 0n;
    for (const cell of cells) {
      const replaced = named.get(cell);
      const reference = replaced === undefined ? undefined : decoded.get(replaced);
      if (reference === undefined) continue;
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

  static cell(this: void, { table, rowId, cell }: Cell): string {
    return `${table}\u0000${rowId}\u0000${cell}`;
  }

  /** {@link RoomLaw} */
  static digest(this: void, room: string, header: Uint8Array): Uint8Array {
    return new Hasher(Domain.ROOM_FRAME).text(room).bytes(header).finish();
  }

  static #sources(this: void, bytes: ArrayBuffer): Uint8Array[] {
    const input = new Reader(new Uint8Array(bytes));
    return Array.from({ length: input.count() }, () => input.take(REFERENCE));
  }

  async #verify({ room, header, signature }: RoomFrame): Promise<Verified | undefined> {
    if (signature.byteLength !== SIGNATURE) return undefined;
    const bytes = new Uint8Array(header);
    const digest = Room.digest(room, bytes);
    let decoded: Header;
    try {
      decoded = Header.decode(bytes, digest);
    } catch {
      // {@link RoomLaw}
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

  /** {@link RoomLaw}, {@link Ranked} */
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
        // {@link RoomLaw}
        signer = null;
      }
    this.#keys.set(name, signer);
    return signer;
  }

  /** {@link RoomLaw}; docs/spec/sync/keys.yaml, Slot */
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

  /** {@link ScopeLaw} */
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

  /** {@link Ranked}, {@link Succeeded}, {@link Staged} */
  async #era(audience: Doc<"keyrings">, anchor: number): Promise<Era> {
    const stated =
      audience.succeeds === undefined ? undefined : Room.#op(await this.#entry(audience._id, 1));
    const successions = stated?.op === "succeeds" ? stated.successions : 0;
    let removals = 0;
    if (audience.user !== undefined) {
      for await (const entry of this.ctx.db
        .query("entries")
        .withIndex("by_keyring_and_at", (q) => q.eq("keyring", audience._id).lt("at", anchor)))
        if (Room.#op(new Uint8Array(entry.bytes))?.op === "remove") removals += 1;
      return { successions, removals };
    }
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

  /** docs/spec/sync/keys.yaml, Slot */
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

  static #op(this: void, bytes: Uint8Array | undefined): Op | undefined {
    if (bytes === undefined) return undefined;
    try {
      return readEntry(new Reader(bytes)).body.op;
    } catch {
      // {@link RoomLaw}
      return undefined;
    }
  }
}
