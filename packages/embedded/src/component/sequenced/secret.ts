import type { MutationCtx, QueryCtx } from "../server";
import type { Rotated } from "../../../../../docs/spec/sync/drift.yaml";

/**
 * The component's secret, which keys every seal it hands out (capabilities, handles, base
 * tokens): the one `keys` row, which the grants of page registrations share under their own
 * domain. The first mutation that settles a record or starts a field makes it, so every field,
 * receipt and seal finds it, and a read before any finds none and seals nothing.
 */
export class Secret {
  /** Bytes of the deployment's secret. */
  static readonly BYTES = 32;

  static async find(this: void, db: QueryCtx["db"]): Promise<Uint8Array | undefined> {
    const key = await db.query("keys").first();
    return key === null ? undefined : new Uint8Array(key.secret);
  }

  static async open(this: void, db: MutationCtx["db"]): Promise<Uint8Array> {
    return (await Secret.find(db)) ?? (await Secret.make(db));
  }

  static async make(this: void, db: MutationCtx["db"]): Promise<Uint8Array> {
    const secret = crypto.getRandomValues(new Uint8Array(Secret.BYTES));
    await db.insert("keys", { secret: secret.slice().buffer });
    return secret;
  }

  /** {@link Rotated}: a deployment that has minted none keeps none. */
  static async rotate(this: void, db: MutationCtx["db"]): Promise<void> {
    const key = await db.query("keys").first();
    if (key === null) return;
    const secret = crypto.getRandomValues(new Uint8Array(Secret.BYTES));
    await db.replace("keys", key._id, { secret: secret.buffer });
  }
}
