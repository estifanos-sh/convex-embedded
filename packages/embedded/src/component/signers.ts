import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { Reader } from "../lib/reader";
import { type Entry, type Op, readEntry } from "../lib/sealed";
import type { Era } from "../sequence/room/rank";
import { decodeNamed } from "../sequence/room/scope";
import { Audience } from "./audience";
import type { Signer } from "./sequenced/admissions";
import type { Doc, QueryCtx } from "./server";
import type { Staged, Succeeded } from "../../../../docs/spec/sync/keys.yaml";
import type { Room as RoomLaw, Eras, Verified } from "../../../../docs/spec/sync/peers.yaml";

/** {@link Verified} */
export type Named = Pick<Signer, "room" | "anchor" | "log" | "account" | "device">;

/** {@link Verified} */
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
    const accounted = decodeNamed(room).kind === "account";
    if (accounted && author.device !== 1) return undefined;
    const anchored = await this.anchored({ room, anchor, log });
    if (anchored === undefined) return undefined;
    const { audience: keyring, tip } = anchored;
    if (accounted) {
      const key = Signers.#seated(await this.#beside(tip, keyring, author.account - 1));
      return key === undefined ? undefined : { key, era: await this.#era(keyring, tip) };
    }
    const admitted = Signers.#body(await this.#beside(tip, keyring, author.account - 1));
    const op = admitted?.op;
    const account =
      (op?.op === "root" || op?.op === "add") && op.member.kind === "account"
        ? op.member.key
        : op?.op === "invited"
          ? admitted?.anchor?.account
          : undefined;
    if (account === undefined) return undefined;
    const head = await this.ctx.db
      .query("keyrings")
      .withIndex("by_root", (q) => q.eq("root", Hex.encode(account)))
      .unique();
    if (head?.user === undefined) return undefined;
    const key = Signers.#seated(await this.#entry(head, author.device - 1));
    return key === undefined ? undefined : { key, era: await this.#era(keyring, tip) };
  }

  /** {@link Verified} */
  async anchored({ room, anchor, log }: Pick<Named, "room" | "anchor" | "log">) {
    if (anchor < 1) return undefined;
    if (decodeNamed(room).kind === "account") {
      const head = await this.ctx.db
        .query("keyrings")
        .withIndex("by_root", (q) => q.eq("root", room))
        .unique();
      if (head?.user === undefined || anchor > head.length) return undefined;
      const tip = await this.#entry(head, anchor - 1);
      return tip !== undefined && Signers.#chained(tip) === log
        ? { audience: head, tip }
        : undefined;
    }
    for await (const audience of this.ctx.db
      .query("keyrings")
      .withIndex("by_row", (q) => q.eq("row", room))) {
      if (audience.user !== undefined || anchor > audience.length) continue;
      const tip = await this.#entry(audience, anchor - 1);
      if (tip !== undefined && Signers.#chained(tip) === log) return { audience, tip };
    }
    return undefined;
  }

  /** {@link Eras}, {@link Succeeded}, {@link Staged} */
  async #era(audience: Doc<"keyrings">, tip: Doc<"entries">): Promise<Era> {
    const stated =
      audience.succeeds === undefined
        ? undefined
        : Signers.#op(await this.#beside(tip, audience, 1));
    return {
      successions: stated?.op === "succeeds" ? stated.successions : 0,
      removals: tip.removals,
    };
  }

  /** {@link Staged} */
  async #entry(keyring: Doc<"keyrings">, at: number): Promise<Doc<"entries"> | undefined> {
    return (await Audience.entry(this.ctx.db, keyring._id, at)) ?? undefined;
  }

  /** {@link Staged} */
  async #beside(
    tip: Doc<"entries">,
    keyring: Doc<"keyrings">,
    at: number,
  ): Promise<Doc<"entries"> | undefined> {
    return at === tip.at ? tip : await this.#entry(keyring, at);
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
    return Signers.#body(row)?.op;
  }

  static #body(this: void, row: Doc<"entries"> | undefined): Entry["body"] | undefined {
    if (row === undefined) return undefined;
    try {
      return readEntry(new Reader(new Uint8Array(row.bytes))).body;
    } catch {
      // {@link RoomLaw}
      return undefined;
    }
  }
}
