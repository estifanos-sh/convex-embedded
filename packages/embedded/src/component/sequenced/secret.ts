import { EmbeddedInvariantError } from "../../lib/error";
import type { MutationCtx, QueryCtx } from "../server";

/** Bytes of the deployment's secret. */
const KEY_BYTES = 32;

/**
 * The component's secret, which keys every seal it hands out (capabilities, handles, base
 * tokens): the one `keys` row, which the grants of page registrations share under their own
 * domain. The first mutation that settles a record or starts a field makes it, so every field,
 * receipt and seal finds it, and a read before any finds none and seals nothing.
 */
export class Secret {
  static async read(this: void, db: QueryCtx["db"]): Promise<Uint8Array> {
    const secret = await Secret.find(db);
    if (secret === undefined)
      throw new EmbeddedInvariantError("sequencer: no secret before a field");
    return secret;
  }

  static async find(this: void, db: QueryCtx["db"]): Promise<Uint8Array | undefined> {
    const key = await db.query("keys").first();
    return key === null ? undefined : new Uint8Array(key.secret);
  }

  static async open(this: void, db: MutationCtx["db"]): Promise<Uint8Array> {
    const held = await Secret.find(db);
    if (held !== undefined) return held;
    const secret = crypto.getRandomValues(new Uint8Array(KEY_BYTES));
    await db.insert("keys", { secret: secret.slice().buffer });
    return secret;
  }
}
