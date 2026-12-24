import { type Infer, v } from "convex/values";

import { Cells } from "../lib/cells";
import { Hex } from "../lib/digest";
import { hostedError, movedRefused } from "../lib/error";
import { Rows } from "../lib/rows";
import { Keyrings } from "./keyring";
import type { RoomUnit } from "./room";
import { Roots } from "./roots";
import type { resealValidator } from "./sequenced/answers";
import type { Doc, QueryCtx } from "./server";
import type { Audience, Image, Rooted } from "../../../../docs/spec/fields/sealed.yaml";
import type {
  Borne,
  Resealed,
  Sender,
  Succeeded,
  Withheld,
} from "../../../../docs/spec/sync/keys.yaml";

/** {@link Audience}; docs/spec/fields/sealed.yaml, Envelope */
export const sealedHandleValidator = () =>
  v.object({
    field: v.string(),
    audience: v.string(),
    table: v.string(),
    handle: v.string(),
  });
export type SealedHandle = Infer<ReturnType<typeof sealedHandleValidator>>;

/** {@link Audience}, {@link Resealed} */
export const audienceHandleValidator = () =>
  v.object({ table: v.string(), row: v.string(), handle: v.string() });
export type AudienceHandle = Infer<ReturnType<typeof audienceHandleValidator>>;

/** {@link Audience}; docs/spec/mutations/nested.yaml, Seated */
export const envelopedValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    sealed: v.optional(audienceHandleValidator()),
  });
export type Enveloped = Infer<ReturnType<typeof envelopedValidator>>;

/** {@link Withheld}, {@link Audience} */
export const sendersValidator = () => v.optional(v.array(audienceHandleValidator()));

/** {@link Audience} */
export const MOVED = "A sealed write's envelope is sealed to an audience its row no longer has.";

/** {@link Resealed} */
export type Reseal = Infer<ReturnType<typeof resealValidator>>;

/** {@link Resealed} */
export type Decided =
  | { kind: "refused"; error: ReturnType<typeof movedRefused | typeof hostedError> }
  | { kind: "reseal"; reseal: Reseal[] }
  | undefined;

/** {@link Resealed}, {@link Borne} */
interface Asked {
  readonly handles: readonly AudienceHandle[];
  readonly principal?: string | undefined;
  readonly resealed: readonly string[];
  readonly rooted?: Rows<true> | undefined;
}

/** {@link Sender}, {@link Audience}, {@link Withheld}, {@link Resealed} */
export class Senders {
  readonly #filed = new Map<string, Doc<"senders">[]>();

  constructor(private readonly ctx: QueryCtx) {}

  /** {@link Audience}, {@link Withheld} */
  async hold(units: readonly RoomUnit[]): Promise<boolean> {
    const seen = new Cells();
    for (const { cells, room, sealed = [] } of units) {
      const written = new Set(cells);
      for (const { field, audience, table, handle } of sealed) {
        if (!written.has(field) && !written.has(audience)) continue;
        if (room === undefined) return false;
        if (seen.has(table, room, handle)) continue;
        seen.add(table, room, handle);
        const records = await this.#records(handle);
        if (records.length > 0 && !(await this.#names(records, table, room))) return false;
      }
    }
    return true;
  }

  /** {@link Resealed} */
  async decide({ handles, principal, resealed, rooted }: Asked): Promise<Decided> {
    const named = new Set(resealed);
    const keyrings = new Keyrings(this.ctx);
    const roots = new Roots(this.ctx.db);
    const heads = new Rows<Doc<"keyrings"> | null>();
    const older = new Rows<string[]>();
    let lost = false;
    for (const { table, row, handle } of handles) {
      let head = heads.get(table, row);
      if (head === undefined) {
        head = await roots.status(table, row, "keyed", "keyless");
        heads.set(table, row, head);
      }
      const records = await this.#records(handle);
      if (head?.status.kind !== "keyed") {
        if (head !== null && (await roots.rooted(table, row)) === "keyless")
          return Senders.#keyless(table);
        if (records.length > 0 && !(await this.#names(records, table, row)))
          return Senders.#moved();
        // docs/spec/sync/keys.yaml, Borne, Resealed
        lost ||=
          records.length === 0 &&
          rooted?.has(table, row) !== true &&
          (named.has(handle) || (await roots.status(table, row, "staged")) === null);
        continue;
      }
      const key = head.status.key;
      const id = head._id;
      if (records.some((filed) => filed.keyring === id && filed.key === key)) continue;
      if (records.length > 0 && named.has(handle)) return Senders.#moved();
      const stale = older.get(table, row) ?? [];
      stale.push(handle);
      older.set(table, row, stale);
    }
    const reseal: Reseal[] = [];
    for (const [table, row, stale] of older.entries()) {
      const head = heads.get(table, row);
      if (head === undefined || head === null) continue;
      if (principal === undefined || !(await keyrings.seats(principal, head)))
        return Senders.#moved();
      const generation = await keyrings.newest(head);
      for (const handle of stale) {
        const bytes = named.has(handle) ? undefined : Hex.decode(handle);
        if (bytes === undefined) lost = true;
        else reseal.push({ handle: bytes.slice().buffer, generation, row });
      }
    }
    if (lost) return Senders.#lost();
    return reseal.length === 0 ? undefined : { kind: "reseal", reseal };
  }

  /** {@link Resealed} */
  async hosted(handles: readonly AudienceHandle[], principal: string | undefined): Promise<void> {
    const resealed = handles.map(({ handle }) => handle);
    const decided = await this.decide({ handles, principal, resealed });
    if (decided?.kind === "refused") throw decided.error;
  }

  /** {@link Sender} */
  async #records(handle: string): Promise<readonly Doc<"senders">[]> {
    const held = this.#filed.get(handle);
    if (held !== undefined) return held;
    const records = await this.ctx.db
      .query("senders")
      .withIndex("by_sender", (q) => q.gte("sender", handle).lt("sender", `${handle}g`))
      .collect();
    this.#filed.set(handle, records);
    return records;
  }

  /** {@link Succeeded} */
  async #names(records: readonly Doc<"senders">[], table: string, row: string): Promise<boolean> {
    for (const keyring of new Set(records.map((record) => record.keyring))) {
      const head = await this.ctx.db.get("keyrings", keyring);
      if (head?.table !== table || head.row !== row) continue;
      if (head.status.kind === "keyed" || head.status.kind === "succeeded") return true;
    }
    return false;
  }

  static #moved(this: void): Decided {
    return { kind: "refused", error: movedRefused(MOVED) };
  }

  /** {@link Image}, {@link Rooted} */
  static #keyless(this: void, table: string): Decided {
    const message = `A sealed write leaves its envelope in a keyless audience of ${table}, whose values are plain.`;
    return { kind: "refused", error: hostedError("EMBEDDED_INVALID_ARGUMENT", message) };
  }

  /** {@link Resealed} */
  static #lost(this: void): Decided {
    const message = "A sealed write names a sender record its device no longer holds.";
    return { kind: "refused", error: hostedError("EMBEDDED_REJECTED", message) };
  }
}
