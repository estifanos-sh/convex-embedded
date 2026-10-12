import { EmbeddedInvariantError } from "../../lib/error";
import type { MutationCtx, QueryCtx } from "../server";

/** Bytes of the deployment's secret. */
const KEY_BYTES = 32;

/**
 * The component's secret, which keys every seal it hands out (capabilities, handles, base
 * tokens): the one `keys` row, which the grants of page registrations share under their own
 * domain. A field's creation makes it, so every read of a field finds it.
 */
export class Secret {
  static async read(this: void, db: QueryCtx["db"]): Promise<Uint8Array> {
    const key = await db.query("keys").first();
    if (key === null) throw new EmbeddedInvariantError("sequencer: no secret before a field");
    return new Uint8Array(key.secret);
  }

  static async open(this: void, db: MutationCtx["db"]): Promise<void> {
    if ((await db.query("keys").first()) !== null) return;
    const secret = crypto.getRandomValues(new Uint8Array(KEY_BYTES));
    await db.insert("keys", { secret: secret.slice().buffer });
  }
}
