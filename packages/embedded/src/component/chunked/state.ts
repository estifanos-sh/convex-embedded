/**
 * A field's containers as its control holds them, one framed byte string:
 *
 * ```text
 * state  = lp(router) opt(lp(directory)) opt(lp(head)) uv(n) nested*
 * nested = uv(keys) str(key)* lp(router) opt(lp(directory))
 * ```
 *
 * `head` is the root's first chunk, which the control holds inline while the whole state fits one
 * part, so a small field's push reads one document; past that the chunk is its own document, as
 * every other chunk is, and a reader whose ops land elsewhere never reads it. A keyed root and a
 * nested container hold none. The state is parted as any other document is ({@link Parted}).
 */
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Parted } from "../../../../../docs/spec/fields/log.yaml";

/** A nested container's router and the directory beside it, by its address. */
export interface Nested {
  readonly address: readonly string[];
  readonly router: Uint8Array;
  readonly directory?: Uint8Array;
}

export class State {
  constructor(
    readonly router: Uint8Array,
    readonly directory: Uint8Array | undefined,
    readonly head: Uint8Array | undefined,
    readonly nested: readonly Nested[],
  ) {}

  encode(): Uint8Array {
    const out = new Bytes();
    State.#container(out, this.router, this.directory);
    out.bool(this.head !== undefined);
    if (this.head !== undefined) out.bytes(this.head);
    out.count(this.nested.length);
    for (const each of this.nested) {
      out.count(each.address.length);
      for (const key of each.address) out.str(key);
      State.#container(out, each.router, each.directory);
    }
    return out.finish();
  }

  static decode(this: void, bytes: Uint8Array): State {
    const reader = new Reader(bytes);
    const router = reader.bytes();
    const directory = reader.bool() ? reader.bytes() : undefined;
    const head = reader.bool() ? reader.bytes() : undefined;
    const nested: Nested[] = [];
    for (let n = reader.count(); n > 0; n--) {
      const address: string[] = [];
      for (let keys = reader.count(); keys > 0; keys--) address.push(reader.str());
      const routed = reader.bytes();
      const shelves = reader.bool() ? reader.bytes() : undefined;
      nested.push({
        address,
        router: routed,
        ...(shelves === undefined ? {} : { directory: shelves }),
      });
    }
    reader.finish();
    return new State(router, directory, head, nested);
  }

  static #container(
    this: void,
    out: Bytes,
    router: Uint8Array,
    directory: Uint8Array | undefined,
  ): void {
    out.bytes(router);
    out.bool(directory !== undefined);
    if (directory !== undefined) out.bytes(directory);
  }
}
