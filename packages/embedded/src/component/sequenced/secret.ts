import { Hasher } from "../../lib/digest";
import { Keyed } from "../../lib/domain";
import type { MutationCtx, QueryCtx } from "../server";
import { Contract } from "../contract";
import type { Stood } from "../stamp";
import type { Rotated } from "../../../../../docs/spec/sync/drift.yaml";
import type { Sealed } from "../../../../../docs/spec/sync/pages.yaml";

/** {@link Sealed} */
export class Secret {
  static readonly BYTES = 32;

  constructor(readonly bytes: Uint8Array) {}

  /** {@link Rotated} */
  static decode(this: void, row: Stood): Secret | undefined {
    return row?.secret === undefined ? undefined : new Secret(new Uint8Array(row.secret));
  }

  /** {@link Sealed} */
  static keys(this: void, row: Stood): { mac: ArrayBuffer } {
    const mac = Secret.decode(row)?.mac;
    if (mac === undefined) throw Contract.unsealed();
    return { mac: mac.slice().buffer };
  }

  static async find(this: void, db: QueryCtx["db"]): Promise<Secret | undefined> {
    return Secret.decode((await Contract.open(db)).row);
  }

  /** {@link Rotated} */
  static mint(this: void): Uint8Array<ArrayBuffer> {
    return crypto.getRandomValues(new Uint8Array(Secret.BYTES));
  }

  /** {@link Rotated} */
  static async rotate(this: void, db: MutationCtx["db"]): Promise<void> {
    const { row } = await Contract.open(db);
    if (row?.secret === undefined) return;
    await db.patch("contracts", row._id, { secret: Secret.mint().buffer });
  }

  /** {@link Sealed} */
  get mac(): Uint8Array {
    return Hasher.keyed(Keyed.MAC, this.bytes).fixed(Uint8Array.of(0)).finish();
  }
}
