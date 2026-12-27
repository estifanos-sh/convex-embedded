import { type Held, type KeyType, type Usage, USAGES } from "./key";
import { Serde } from "./serde";
import type { Keyed } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Keyed} */
export class Usages {
  /** {@link Keyed} */
  static decode(value: unknown): Usage[] {
    const out: Usage[] = [];
    for (const usage of Serde.sequence(value, (item) => Serde.variant(item, USAGES))) {
      if (!out.includes(usage)) out.push(usage);
    }
    return out;
  }

  /** {@link Keyed} */
  static roles(kind: "sign" | "derive" | "encrypt" | "encapsulate"): {
    private: Usage[];
    public: Usage[];
    use: string;
  } {
    switch (kind) {
      case "sign":
        return { private: ["sign"], public: ["verify"], use: "sig" };
      case "derive":
        return { private: ["deriveKey", "deriveBits"], public: [], use: "enc" };
      case "encapsulate":
        return {
          private: ["decapsulateKey", "decapsulateBits"],
          public: ["encapsulateKey", "encapsulateBits"],
          use: "enc",
        };
      default:
        return { private: ["decrypt", "unwrapKey"], public: ["encrypt", "wrapKey"], use: "enc" };
    }
  }

  /** {@link Keyed} */
  static subset(usages: readonly Usage[], allowed: readonly Usage[]): void {
    if (!usages.every((usage) => allowed.includes(usage))) {
      throw new DOMException("invalid key_usages", "SyntaxError");
    }
  }

  /** {@link Keyed} */
  static useless(type: KeyType, usages: readonly Usage[]): void {
    if (type !== "public" && usages.length === 0)
      throw new DOMException("invalid key usages", "SyntaxError");
  }

  /** {@link Keyed} */
  static require(held: Held, usage: Usage): void {
    if (!held.usages.includes(usage)) {
      throw new DOMException(`CryptoKey does not have "${usage}" usage`, "InvalidAccessError");
    }
  }

  /** {@link Keyed} */
  static kept(usages: readonly Usage[], kept: readonly Usage[]): Usage[] {
    return usages.filter((usage) => kept.includes(usage));
  }

  /** {@link Keyed} */
  static variant(usage: Usage): string {
    return usage.charAt(0).toUpperCase() + usage.slice(1);
  }
}
