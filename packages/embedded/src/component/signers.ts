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
  constructor(private readonly db: QueryCtx["db"]) {}

  /** {@link RoomLaw}; docs/spec/sync/keys.yaml, Slot */
  async find({ room, anchor, log, ...author }: Named): Promise<Found | undefined> {
    if (author.account < 1 || author.device < 1 || author.account > anchor) return undefined;
    if (decodeNamed(room).kind === "account")
      return await this.#accounted(room, author, anchor, log);
    for await (const audience of this.db
      .query("keyrings")
      .withIndex("by_row", (q) => q.eq("row", room))) {
      if (audience.user !== undefined || anchor > audience.length) continue;
      const tip = await this.#entry(audience._id, anchor - 1);
      if (
        tip === undefined ||
        Hex.encode(new Hasher(Domain.SEAL_ENTRY).fixed(tip).finish()) !== log
      )
        continue;
      const admitted = Signers.#op(await this.#entry(audience._id, author.account - 1));
      const account =
        (admitted?.op === "root" || admitted?.op === "add") && admitted.member.kind === "account"
          ? admitted.member.key
          : admitted?.op === "invited"
            ? admitted.member
            : undefined;
      if (account === undefined) return undefined;
      const head = await this.db
        .query("keyrings")
        .withIndex("by_root", (q) => q.eq("root", Hex.encode(account)))
        .unique();
      if (head?.user === undefined) return undefined;
      const key = Signers.#seated(await this.#entry(head._id, author.device - 1));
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
  ): Promise<Found | undefined> {
    if (author.device !== 1) return undefined;
    const head = await this.db
      .query("keyrings")
      .withIndex("by_root", (q) => q.eq("root", room))
      .unique();
    if (head?.user === undefined || anchor > head.length) return undefined;
    const tip = await this.#entry(head._id, anchor - 1);
    if (tip === undefined || Hex.encode(new Hasher(Domain.SEAL_ENTRY).fixed(tip).finish()) !== log)
      return undefined;
    const key = Signers.#seated(await this.#entry(head._id, author.account - 1));
    return key === undefined ? undefined : { key, era: await this.#era(head, anchor) };
  }

  /** {@link Ranked}, {@link Succeeded}, {@link Staged} */
  async #era(audience: Doc<"keyrings">, anchor: number): Promise<Era> {
    const stated =
      audience.succeeds === undefined ? undefined : Signers.#op(await this.#entry(audience._id, 1));
    const successions = stated?.op === "succeeds" ? stated.successions : 0;
    let removals = 0;
    if (audience.user !== undefined) {
      for await (const entry of this.db
        .query("entries")
        .withIndex("by_keyring_and_at", (q) => q.eq("keyring", audience._id).lt("at", anchor)))
        if (Signers.#op(new Uint8Array(entry.bytes))?.op === "remove") removals += 1;
      return { successions, removals };
    }
    const runs = new Map<string, number | undefined>();
    for await (const entry of this.db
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
              await this.db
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
    const row = await this.db
      .query("entries")
      .withIndex("by_keyring_and_at", (q) => q.eq("keyring", keyring).eq("at", at))
      .unique();
    return row === null ? undefined : new Uint8Array(row.bytes);
  }

  /** docs/spec/sync/keys.yaml, Slot */
  static #seated(this: void, bytes: Uint8Array | undefined): Uint8Array | undefined {
    const seated = Signers.#op(bytes);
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
