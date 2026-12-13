import { Hasher } from "../../lib/digest";
import { Keyed } from "../../lib/domain";
import type { MutationCtx, QueryCtx } from "../server";
import type { Rotated } from "../../../../../docs/spec/sync/drift.yaml";
import type { Capability } from "../../../../../docs/spec/fields/disclosure.yaml";
import type { Sealed } from "../../../../../docs/spec/sync/pages.yaml";

/** {@link Sealed} */
export class Secret {
  static readonly BYTES = 32;

  constructor(readonly bytes: Uint8Array) {}

  static async find(this: void, db: QueryCtx["db"]): Promise<Secret | undefined> {
    const key = await db.query("keys").first();
    return key === null ? undefined : new Secret(new Uint8Array(key.secret));
  }

  static async open(this: void, db: MutationCtx["db"]): Promise<Secret> {
    const held = await Secret.find(db);
    if (held !== undefined) return held;
    const bytes = crypto.getRandomValues(new Uint8Array(Secret.BYTES));
    await db.insert("keys", { secret: bytes.slice().buffer });
    return new Secret(bytes);
  }

  /** {@link Rotated} */
  static async rotate(this: void, db: MutationCtx["db"]): Promise<void> {
    const key = await db.query("keys").first();
    if (key === null) return;
    const secret = crypto.getRandomValues(new Uint8Array(Secret.BYTES));
    await db.replace("keys", key._id, { secret: secret.buffer });
  }

  /** {@link Sealed} */
  get span(): { mac: ArrayBuffer; key: ArrayBuffer; caps: ArrayBuffer } {
    const derive = (label: number) =>
      Hasher.keyed(Keyed.SPAN, this.bytes).fixed(Uint8Array.of(label)).finish();
    return {
      mac: derive(0).slice().buffer,
      key: derive(1).slice(0, 16).buffer,
      caps: this.caps.slice().buffer,
    };
  }

  /** {@link Capability} */
  get caps(): Uint8Array {
    return Hasher.keyed(Keyed.CAPABILITY, this.bytes).fixed(Uint8Array.of(0)).finish();
  }
}
