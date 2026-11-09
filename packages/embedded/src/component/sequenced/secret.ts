import { Hasher } from "../../lib/digest";
import { Keyed } from "../../lib/domain";
import type { MutationCtx, QueryCtx } from "../server";
import type { Rotated } from "../../../../../docs/spec/sync/drift.yaml";
import type { Capability } from "../../../../../docs/spec/fields/disclosure.yaml";
import type { Sealed } from "../../../../../docs/spec/sync/pages.yaml";

/**
 * The component's secret, which keys every seal it hands out (capabilities, handles, base
 * tokens, span bounds): the one `keys` row. The component's first stamp makes it, as does the
 * first mutation that settles a record or starts a field, so every field, receipt and seal finds
 * it, and a read before any finds none and seals nothing.
 */
export class Secret {
  /** Bytes of the deployment's secret. */
  static readonly BYTES = 32;

  static async find(this: void, db: QueryCtx["db"]): Promise<Uint8Array | undefined> {
    const key = await db.query("keys").first();
    return key === null ? undefined : new Uint8Array(key.secret);
  }

  /** {@link Sealed}: the keys a page's bounds and capabilities are sealed under, none before the secret. */
  static async span(
    this: void,
    db: QueryCtx["db"],
  ): Promise<{ mac: ArrayBuffer; key: ArrayBuffer; caps: ArrayBuffer } | undefined> {
    const secret = await Secret.find(db);
    if (secret === undefined) return undefined;
    const derive = (label: number) =>
      Hasher.keyed(Keyed.SPAN, secret).fixed(Uint8Array.of(label)).finish();
    return {
      mac: derive(0).slice().buffer,
      key: derive(1).slice(0, 16).buffer,
      caps: Secret.caps(secret).slice().buffer,
    };
  }

  /** {@link Capability}: the key every capability is sealed under, derived from the secret. */
  static caps(this: void, secret: Uint8Array): Uint8Array {
    return Hasher.keyed(Keyed.CAPABILITY, secret).fixed(Uint8Array.of(0)).finish();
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
