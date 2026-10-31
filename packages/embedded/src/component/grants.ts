import { Hasher, Hex } from "../lib/digest";
import { Keyed } from "../lib/domain";
import type { MutationCtx, QueryCtx } from "./server";

type Scope = { identity?: string; replicaId: string; era: number };

/** Bytes of the deployment's grant key. */
const KEY_BYTES = 32;

/**
 * The deployment's grants of page registrations. A watching replica's read is a query, which
 * cannot write, so it cannot store what it registers; it hands the replica the registration with
 * a grant, an HMAC-SHA256 keyed by a secret only the component holds, over the registration and the
 * scope (identity, replica, era) it was read under, one grant a registration group at its place.
 * A hold writes only what a grant covers, and each group once (`Pages.write`'s grant), so a replica can neither forge a page nor
 * register one twice by replaying it.
 */
export class Grants<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  /**
   * The grant of each of `digests` under `scope`, an empty one for an empty digest, or `null`
   * before the deployment has a key.
   */
  async sign(scope: Scope, digests: readonly string[]): Promise<string[] | null> {
    const key = await this.ctx.db.query("keys").first();
    if (key === null) return null;
    return digests.map((digest) => (digest === "" ? "" : Grants.#seal(key.secret, scope, digest)));
  }

  /** Whether each `grant` signs its `digest` under `scope`, and the key, which the first hold makes. */
  async redeem(
    this: Grants<MutationCtx>,
    scope: Scope,
    digests: ReadonlyArray<{ digest: string; grant: string }>,
  ): Promise<{ granted: boolean[]; secret: Uint8Array }> {
    const key = await this.ctx.db.query("keys").first();
    const granted = digests.map(({ digest, grant }) => {
      if (key === null || digest === "") return false;
      const expected = Grants.#seal(key.secret, scope, digest);
      // Compared in constant time: how far a forged grant matches says nothing.
      let difference = expected.length ^ grant.length;
      for (let at = 0; at < expected.length; at += 1)
        difference |= expected.charCodeAt(at) ^ grant.charCodeAt(at);
      return difference === 0;
    });
    if (key !== null) return { granted, secret: new Uint8Array(key.secret) };
    const secret = crypto.getRandomValues(new Uint8Array(KEY_BYTES));
    await this.ctx.db.insert("keys", { secret: secret.slice().buffer });
    return { granted, secret };
  }

  static #seal(this: void, secret: ArrayBuffer, scope: Scope, digest: string): string {
    const message = JSON.stringify([scope.identity ?? null, scope.replicaId, scope.era, digest]);
    return Hex.encode(Hasher.keyed(Keyed.GRANT, new Uint8Array(secret)).text(message).finish());
  }
}
