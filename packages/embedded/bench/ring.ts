import { Hasher, Hex } from "../src/lib/digest";
import { Domain } from "../src/lib/domain";
import { type Anchor, type Kind, type Op, type Public, writeWrap } from "../src/lib/sealed";
import { Writer } from "../src/lib/writer";
import { Signer } from "./signer";
import type { Attributed } from "../../../docs/spec/sync/keys.yaml";

/** A `hybrid` wrap's layout (docs/spec/fields/sealed.yaml, Suited): its suite, X-Wing's
 * encapsulated key and the sealed key, each byte string after its length. */
export const WRAPPED = 1 + 2 + 1120 + 1 + 48;
/** A `hybrid` public, X-Wing's encapsulation key. */
const PUBLIC = 1216;
const ZERO = new Uint8Array(32);

export type Wrapped = {
  key: string;
  kind: Kind;
  member: string;
  recipient: ArrayBuffer;
  bytes: ArrayBuffer;
};

const random = (length: number): Uint8Array<ArrayBuffer> =>
  crypto.getRandomValues(new Uint8Array(length));
const buffer = (bytes: Uint8Array): ArrayBuffer => bytes.slice().buffer;

/** A `hybrid` public no key opens, as a deployment that reads none sees every one. */
export const published = (): Public => ({ suite: 2, key: random(PUBLIC) });

/** A `hybrid` wrap's bytes, opened by no key: the shape the component decodes. */
export const wrapping = (): ArrayBuffer => {
  const out = new Writer();
  writeWrap(out, { suite: 2, enc: random(1120), sealed: random(48) });
  return buffer(out.finish());
};

/**
 * A keyring as its member's device builds it: its root, its tip and the newest generation, its
 * entries signed by the device the deployment attributes them to ({@link Attributed}), a fresh
 * one apiece while none is named.
 */
export class Ring {
  root = "";
  tip: Uint8Array = ZERO;
  length = 0;
  key: Uint8Array | undefined;
  /** The device that signs the entries chained next, a fresh one apiece while none is named. */
  signer: Signer | undefined;
  /** Where in its account's log an audience's entries are anchored ({@link Attributed}). */
  anchor: Anchor | undefined;

  /** `ops` as entries chained from the tip, which they advance. */
  async chain(...ops: Op[]): Promise<ArrayBuffer[]> {
    const chained: ArrayBuffer[] = [];
    for (const op of ops) {
      const signer = this.signer ?? (await Signer.open());
      const bytes = await signer.entry(this.tip, op, this.anchor);
      this.tip = new Hasher(Domain.SEAL_ENTRY).fixed(bytes).finish();
      if (this.length === 0) this.root = Hex.encode(this.tip);
      this.length += 1;
      chained.push(buffer(bytes));
    }
    return chained;
  }

  /** A new generation's `Key`, its `prev` linked past the first. */
  rekey(): Op {
    const first = this.key === undefined;
    this.key = random(16);
    return {
      op: "key",
      id: this.key,
      recipient: published(),
      members: random(32),
      ...(first ? {} : { prev: { nonce: random(12), sealed: random(48) } }),
    };
  }

  /** The newest generation's wrap to `member`. */
  wrap(kind: Kind, member: string, recipient: Uint8Array): Wrapped {
    if (this.key === undefined) throw new Error("a wrap before the first key");
    return {
      key: Hex.encode(this.key),
      kind,
      member,
      recipient: buffer(recipient),
      bytes: wrapping(),
    };
  }
}
