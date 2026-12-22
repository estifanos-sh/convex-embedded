import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { Reader } from "../lib/reader";
import { type Op, readEntry } from "../lib/sealed";
import type { Author, Era } from "../sequence/room/rank";
import { decodeNamed } from "../sequence/room/scope";
import type { Signer } from "./sequenced/admissions";
import type { Doc, Id, QueryCtx } from "./server";
import type { Staged, Succeeded } from "../../../../docs/spec/sync/keys.yaml";
import type {
  Ranked,
  Room as RoomLaw,
  Scope as ScopeLaw,
} from "../../../../docs/spec/sync/peers.yaml";

/** {@link Ranked} */
export type Named = Pick<Signer, "room" | "anchor" | "log" | "account" | "device">;

/** {@link Ranked} */
export interface Found {
  readonly key: Uint8Array;
  readonly era: Era;
}

/** {@link RoomLaw} */
export class Signers {
  constructor(private readonly ctx: QueryCtx) {}

  /** {@link RoomLaw}; docs/spec/sync/keys.yaml, Slot */
  async find({ room, anchor, log, ...author }: Named): Promise<Found | undefined> {
    if (author.account < 1 || author.device < 1 || author.account > anchor) return undefined;
    if (decodeNamed(room).kind === "account")
      return await this.#accounted(room, author, anchor, log);
    for await (const audience of this.ctx.db
      .query("keyrings")
      .withIndex("by_row", (q) => q.eq("row", room))) {
      if (audience.user !== undefined || anchor > audience.length) continue;
      const tip = await this.#entry(audience._id, anchor - 1);
      if (tip === undefined || Signers.#chained(tip) !== log) continue;
      const admitted = Signers.#op(await this.#entry(audience._id, author.account - 1));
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
      const key = Signers.#seated(await this.#entry(head._id, author.device - 1));
      return key === undefined ? undefined : { key, era: await this.#era(audience, tip) };
    }
    return undefined;
  }

  /** {@link ScopeLaw} */
  async #accounted(
    room: string,
    author: Author,
    anchor: number,
    log: string,
  ): Promise<Found | undefined> {
    if (author.device !== 1) return undefined;
    const head = await this.ctx.db
      .query("keyrings")
      .withIndex("by_root", (q) => q.eq("root", room))
      .unique();
    if (head?.user === undefined || anchor > head.length) return undefined;
    const tip = await this.#entry(head._id, anchor - 1);
    if (tip === undefined || Signers.#chained(tip) !== log) return undefined;
    const key = Signers.#seated(await this.#entry(head._id, author.account - 1));
    return key === undefined ? undefined : { key, era: await this.#era(head, tip) };
  }

  /** {@link Ranked}, {@link Succeeded}, {@link Staged} */
  async #era(audience: Doc<"keyrings">, tip: Doc<"entries">): Promise<Era> {
    const stated =
      audience.succeeds === undefined ? undefined : Signers.#op(await this.#entry(audience._id, 1));
    return {
      successions: stated?.op === "succeeds" ? stated.successions : 0,
      removals: tip.removals,
    };
  }

  /** {@link Staged}: the row at `at` is the one appended there, or else the staged run's the first
   * entry appended past it joined to the log. */
  async #entry(keyring: Id<"keyrings">, at: number): Promise<Doc<"entries"> | undefined> {
    const appended = await this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_staged_and_at", (q) =>
        q.eq("keyring", keyring).eq("staged", undefined).eq("at", at),
      )
      .unique();
    if (appended !== null) return appended;
    const after = (
      await this.ctx.db
        .query("entries")
        .withIndex("by_keyring_and_staged_and_at", (q) =>
          q.eq("keyring", keyring).eq("staged", undefined).gt("at", at),
        )
        .first()
    )?.after;
    if (after === undefined) return undefined;
    const joined = await this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_staged_and_run", (q) =>
        q.eq("keyring", keyring).eq("staged", after.staged).eq("run", after.run).eq("at", at),
      )
      .unique();
    return joined ?? undefined;
  }

  static #chained(this: void, tip: Doc<"entries">): string {
    return Hex.encode(new Hasher(Domain.SEAL_ENTRY).fixed(new Uint8Array(tip.bytes)).finish());
  }

  /** docs/spec/sync/keys.yaml, Slot */
  static #seated(this: void, row: Doc<"entries"> | undefined): Uint8Array | undefined {
    const seated = Signers.#op(row);
    return (seated?.op === "root" || seated?.op === "add") && seated.member.kind === "device"
      ? seated.member.key
      : seated?.op === "reset"
        ? seated.keep
        : seated?.op === "approved"
          ? seated.member
          : undefined;
  }

  static #op(this: void, row: Doc<"entries"> | undefined): Op | undefined {
    if (row === undefined) return undefined;
    try {
      return readEntry(new Reader(new Uint8Array(row.bytes))).body.op;
    } catch {
      // {@link RoomLaw}
      return undefined;
    }
  }
}
