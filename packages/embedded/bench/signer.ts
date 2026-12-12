import { type Anchor, type Op, writeEntry } from "../src/lib/sealed";
import { Writer } from "../src/lib/writer";
import type { Strict } from "../../../docs/spec/sync/keys.yaml";

const SIGNATURE = 64;
/** What an entry's signature covers before its body: `SIGNED_ENTRY` of `crates/seal/src/log.rs`. */
const SIGNED_ENTRY = new TextEncoder().encode("convex-embedded/seal/signed-entry\0");
const ED25519 = { name: "Ed25519" } as const;

/** A device's Ed25519 key pair, which signs its entries as the deployment verifies them ({@link Strict}). */
export class Signer {
  private constructor(
    readonly key: Uint8Array,
    private readonly secret: CryptoKey,
  ) {}

  static async open(): Promise<Signer> {
    const pair = await crypto.subtle.generateKey(ED25519, true, ["sign", "verify"]);
    const key = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey));
    return new Signer(key, pair.privateKey);
  }

  /** `op` as an entry signed at `prev`, anchored at `anchor` when one is given. */
  async entry(
    prev: Uint8Array,
    op: Op,
    anchor?: Anchor,
    from?: Anchor,
  ): Promise<Uint8Array<ArrayBuffer>> {
    const out = new Writer();
    writeEntry(out, {
      body: {
        suite: 2,
        prev,
        signer: this.key,
        ...(anchor === undefined ? {} : { anchor }),
        op,
        ...(from === undefined ? {} : { from }),
      },
      signature: new Uint8Array(SIGNATURE),
    });
    const bytes = out.finish().slice();
    const body = bytes.subarray(0, bytes.length - SIGNATURE);
    const message = new Uint8Array(SIGNED_ENTRY.length + body.length);
    message.set(SIGNED_ENTRY);
    message.set(body, SIGNED_ENTRY.length);
    const signature = await crypto.subtle.sign(ED25519, this.secret, message);
    bytes.set(new Uint8Array(signature), bytes.length - SIGNATURE);
    return bytes;
  }
}
