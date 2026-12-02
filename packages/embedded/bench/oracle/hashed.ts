/**
 * The bytes every SHA-256 the deployment's code runs absorbs while open, and how many of its
 * inputs were at least `whole` bytes: a held value's digest hashes its one encoding whole
 * (`lib/hash.ts`, `hashValue`), so at a large text's size each such input is one value hashed.
 */
import { Hasher } from "../../src/lib/digest";

export class Hashed {
  bytes = 0;
  wholes = 0;
  /** Each whole input's callers, the nearest of `src` first, by how many it hashed. */
  readonly sites = new Map<string, number>();
  readonly #fixed: unknown = Reflect.get(Hasher.prototype, "fixed");

  constructor(private readonly whole: number) {}

  open(): this {
    const fixed = this.#fixed;
    if (typeof fixed !== "function") return this;
    const count = (bytes: Uint8Array): void => {
      this.bytes += bytes.length;
      if (bytes.length < this.whole) return;
      this.wholes += 1;
      const site = Hashed.#site();
      this.sites.set(site, (this.sites.get(site) ?? 0) + 1);
    };
    Reflect.set(Hasher.prototype, "fixed", function (this: Hasher, bytes: Uint8Array): Hasher {
      count(bytes);
      return Reflect.apply(fixed, this, [bytes]);
    });
    return this;
  }

  static #site(this: void): string {
    return (new Error().stack ?? "")
      .split("\n")
      .map((frame) => /at (?:async )?([^ (]+)/.exec(frame)?.[1] ?? "")
      .filter(
        (name) =>
          name !== "" &&
          !/^(Error|#site|file:|Hashed|Hasher|hashValue|digest|Object\.|Array\.|new Promise|Promise)/.test(
            name,
          ),
      )
      .slice(0, 3)
      .join("<");
  }

  close(): void {
    Reflect.set(Hasher.prototype, "fixed", this.#fixed);
  }
}
