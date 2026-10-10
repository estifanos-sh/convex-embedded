import type { MutationCtx, QueryCtx } from "./server";

type Scope = { identity?: string; replicaId: string; epoch: number };

/** Bytes of the deployment's grant key. */
const KEY_BYTES = 32;

/**
 * The deployment's grants of page registrations. A watching replica's read is a query, which
 * cannot write, so it cannot store what it registers; it hands the replica the registration with
 * a grant, an HMAC-SHA256 keyed by a secret only the component holds, over the registration and the
 * scope (identity, replica, epoch) it was read under. A hold writes only what a grant covers, and
 * each group of it once (`Pages.write`'s grant), so a replica can neither forge a page nor
 * register one twice by replaying it.
 */
export class Grants<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  /** The grant of `digest` under `scope`, or `null` before the deployment has a key. */
  async sign(scope: Scope, digest: string): Promise<string | null> {
    const key = await this.ctx.db.query("keys").first();
    if (key === null) return null;
    const signed = await crypto.subtle.sign(
      "HMAC",
      await Grants.#key(key.secret),
      Grants.#message(scope, digest),
    );
    return Array.from(new Uint8Array(signed), (byte) => byte.toString(16).padStart(2, "0")).join(
      "",
    );
  }

  /** Whether `grant` is the deployment's grant of `digest` under `scope`. */
  async verify(scope: Scope, digest: string, grant: string): Promise<boolean> {
    const key = await this.ctx.db.query("keys").first();
    if (key === null || !/^(?:[0-9a-f]{2})+$/.test(grant)) return false;
    const signature = new Uint8Array(grant.length / 2);
    for (let index = 0; index < signature.length; index += 1)
      signature[index] = Number.parseInt(grant.slice(2 * index, 2 * index + 2), 16);
    // `verify` compares in constant time.
    return await crypto.subtle.verify(
      "HMAC",
      await Grants.#key(key.secret),
      signature,
      Grants.#message(scope, digest),
    );
  }

  /** Makes the deployment's key, once: the first registration read before it is granted again. */
  async open(this: Grants<MutationCtx>): Promise<void> {
    if ((await this.ctx.db.query("keys").first()) !== null) return;
    const secret = crypto.getRandomValues(new Uint8Array(KEY_BYTES));
    await this.ctx.db.insert("keys", { secret: secret.slice().buffer });
  }

  static async #key(this: void, secret: ArrayBuffer): Promise<CryptoKey> {
    return await crypto.subtle.importKey("raw", secret, { name: "HMAC", hash: "SHA-256" }, false, [
      "sign",
      "verify",
    ]);
  }

  static #message(this: void, scope: Scope, digest: string): Uint8Array<ArrayBuffer> {
    return new Uint8Array(
      new TextEncoder().encode(
        JSON.stringify([scope.identity ?? null, scope.replicaId, scope.epoch, digest]),
      ),
    );
  }
}
