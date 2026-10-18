import { type Held, type KeyType, type Usage, USAGES } from "./key";
import { Serde } from "./serde";

/** A key's usages as Convex's ops read and check them (`subtle_crypto/mod.rs`, `crypto_key.rs`). */
export class Usages {
  /** An `IndexSet<KeyUsage>`: each usage once, in the order first given. */
  static decode(value: unknown): Usage[] {
    const out: Usage[] = [];
    for (const usage of Serde.sequence(value, (item) => Serde.variant(item, USAGES))) {
      if (!out.includes(usage)) out.push(usage);
    }
    return out;
  }

  /** Convex's `check_usages_subset`: every usage is one of `allowed`. */
  static subset(usages: readonly Usage[], allowed: readonly Usage[]): void {
    if (!usages.every((usage) => allowed.includes(usage))) {
      throw new DOMException("invalid key_usages", "SyntaxError");
    }
  }

  /** Convex's `check_useless`: a secret or private key with no usage is refused. */
  static useless(type: KeyType, usages: readonly Usage[]): void {
    if (type !== "public" && usages.length === 0)
      throw new DOMException("invalid key usages", "SyntaxError");
  }

  /** Convex's `check_usage`. */
  static require(held: Held, usage: Usage): void {
    if (!held.usages.includes(usage)) {
      throw new DOMException(`CryptoKey does not have "${usage}" usage`, "InvalidAccessError");
    }
  }

  /** The usages of `usages` that are also `kept`, in `usages`' order (an `IndexSet` intersection). */
  static kept(usages: readonly Usage[], kept: readonly Usage[]): Usage[] {
    return usages.filter((usage) => kept.includes(usage));
  }

  /** Rust's `Debug` of a `KeyUsage`: its variant's name. */
  static variant(usage: Usage): string {
    return usage.charAt(0).toUpperCase() + usage.slice(1);
  }
}
