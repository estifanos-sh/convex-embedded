import { Hasher } from "../../lib/digest";
import { Keyed } from "../../lib/domain";
import type { MutationCtx, QueryCtx } from "../server";
import { Stamp, type Stood } from "../stamp";
import type { Rotated } from "../../../../../docs/spec/sync/drift.yaml";
import type { Capability } from "../../../../../docs/spec/fields/disclosure.yaml";

/** {@link Capability} */
export class Secret {
  static readonly BYTES = 32;

  constructor(readonly bytes: Uint8Array) {}

  /** {@link Rotated} */
  static decode(this: void, row: Stood): Secret | undefined {
    return row?.secret === undefined ? undefined : new Secret(new Uint8Array(row.secret));
  }

  static async find(this: void, db: QueryCtx["db"]): Promise<Secret | undefined> {
    return Secret.decode(await Stamp.row(db));
  }

  static async open(this: void, db: MutationCtx["db"]): Promise<Secret> {
    const row = await Stamp.row(db);
    const held = Secret.decode(row);
    if (held !== undefined) return held;
    const bytes = Secret.mint();
    const secret = bytes.slice().buffer;
    if (row === null)
      await db.insert("contracts", { wire: "", status: { kind: "unbegun" }, secret });
    else await db.patch("contracts", row._id, { secret });
    return new Secret(bytes);
  }

  /** {@link Rotated} */
  static mint(this: void): Uint8Array<ArrayBuffer> {
    return crypto.getRandomValues(new Uint8Array(Secret.BYTES));
  }

  /** {@link Rotated} */
  static async rotate(this: void, db: MutationCtx["db"]): Promise<void> {
    const row = await Stamp.row(db);
    if (row?.secret === undefined) return;
    await db.patch("contracts", row._id, { secret: Secret.mint().buffer });
  }

  /** {@link Capability} */
  get caps(): Uint8Array {
    return Hasher.keyed(Keyed.CAPABILITY, this.bytes).fixed(Uint8Array.of(0)).finish();
  }
}
