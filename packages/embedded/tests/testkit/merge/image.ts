import { u64be, vu32, vu64 } from "../../../src/merge/bytes";
import type { ClockTrie } from "../../../src/merge/clock";
import { decodeScalarText, ROOT } from "../../../src/merge/frame";
import { compareBytes, concat, unhex } from "../../../src/merge/identity";
import { Held } from "../../../src/component/merge/held";
import { Window } from "../../../src/component/merge/marks";
import { Order } from "../../../src/component/merge/order";
import { Finding, Tree, type TreeRead } from "../../../src/component/merge/tree";

/** The leading byte of an image: `crates/merge/src/image.rs` `IMAGE_TAG`. */
const IMAGE_TAG = 0x03;
const DIGITS = /^(0|[1-9][0-9]*)$/;
const utf8 = new TextEncoder();

/** One actor's latest group at the image's cut, and the root of the context it stood on. */
export interface Fact {
  readonly actor: Uint8Array;
  readonly counter: bigint;
  readonly height: bigint;
  readonly cut?: Uint8Array;
}

/**
 * A state image: what a field holds at a fold cut, for a device to install instead of replaying the
 * history behind it. Written from the arena's values index alone, so it costs what the field holds
 * and its writers, never its history. `crates/merge/src/image.rs` reads it and documents the bytes.
 * The component's writer moves here into `src` with the pull that ships it.
 */
export class Image {
  static framed(this: void, bytes: Uint8Array): Uint8Array {
    return concat(vu32(bytes.length), bytes);
  }

  /** `actor:counter:ordinal` as its twenty-five bytes. */
  static operation(this: void, id: string): Uint8Array {
    const bytes = decodeScalarText(`${id}/0`);
    if (bytes === undefined) throw new Finding(`arena operation ${id} is malformed`);
    return bytes.subarray(0, 26);
  }

  static #bound(anchor: string | null, inclusive: boolean): Uint8Array {
    if (anchor === null) return Uint8Array.of(0x00);
    const scalar = decodeScalarText(anchor);
    if (scalar === undefined) throw new Finding(`arena mark anchor ${anchor} is malformed`);
    return concat(Uint8Array.of(inclusive ? 0x02 : 0x01), scalar);
  }

  static #window(encoded: string | undefined): Uint8Array {
    if (encoded === undefined) return Uint8Array.of(0x00);
    const window = Window.decode(encoded);
    if (window.kind === "skip") return Uint8Array.of(0x01);
    if (window.kind === "named") return Uint8Array.of(0x02);
    return concat(Uint8Array.of(0x03), Image.#bound(...window.start), Image.#bound(...window.end));
  }

  /**
   * The image of the field whose values index is rooted at `root`, at the cut `facts` names, with
   * every context those facts stand on as `contexts` holds it.
   */
  static async encode(args: {
    readonly epoch: bigint;
    readonly lineage: Uint8Array;
    readonly root: string;
    readonly read: TreeRead;
    readonly facts: readonly Fact[];
    readonly contexts: readonly (readonly [Uint8Array, ClockTrie])[];
  }): Promise<Uint8Array> {
    const entries = await Tree.entries(args.root, args.read);
    const pieces = new Map(entries);
    const groups = new Map<
      string,
      { id: Uint8Array; height: bigint; kept: [number, Uint8Array, Uint8Array][] }
    >();
    const counts: Uint8Array[] = [];
    for (const [key, payload] of entries) {
      const slot: unknown = JSON.parse(key);
      const [tag, container]: unknown[] = Array.isArray(slot) ? slot : [];
      if (tag === "count" && typeof container === "string") {
        if (!/^-?(0|[1-9][0-9]*)$/.test(payload)) throw new Finding("arena count is malformed");
        counts.push(
          concat(
            container === ROOT
              ? Uint8Array.of(0x00)
              : concat(Uint8Array.of(0x01), Image.operation(container)),
            Image.framed(utf8.encode(payload)),
          ),
        );
        continue;
      }
      if (tag === "bytes" || (typeof tag === "string" && Order.tags.has(tag))) continue;
      for (const kept of Held.decode(payload)) {
        const held = await kept.whole(async (piece) => pieces.get(piece));
        const [actor = "", counter = "", ordinal = ""] = held.id.split(":");
        if (!DIGITS.test(ordinal)) throw new Finding(`arena operation ${held.id} is malformed`);
        const group = `${actor}:${counter}`;
        const entry = groups.get(group) ?? {
          id: Image.operation(held.id).subarray(0, 24),
          height: held.height,
          kept: [],
        };
        if (entry.height !== held.height) {
          throw new Finding(`arena group ${group} holds two heights`);
        }
        entry.kept.push([Number(ordinal), unhex(held.bytes), Image.#window(held.window)]);
        groups.set(group, entry);
      }
    }
    const ordered = [...groups.values()].toSorted(
      (left, right) =>
        (left.height < right.height ? -1 : left.height > right.height ? 1 : 0) ||
        compareBytes(left.id, right.id),
    );
    const nodes = new Map<string, Uint8Array>();
    for (const [, trie] of args.contexts) {
      for (const [key, body] of trie.fresh(() => false)) nodes.set(key, body);
    }
    const facts = args.facts.toSorted((left, right) => compareBytes(left.actor, right.actor));
    return concat(
      Uint8Array.of(IMAGE_TAG),
      u64be(args.epoch),
      args.lineage,
      vu32(facts.length),
      ...facts.map((fact) =>
        concat(
          fact.actor,
          vu64(fact.counter),
          vu64(fact.height),
          fact.cut === undefined ? Uint8Array.of(0x00) : concat(Uint8Array.of(0x01), fact.cut),
        ),
      ),
      vu32(args.contexts.length),
      ...args.contexts.map(([root, trie]) => concat(root, Image.framed(trie.summary))),
      vu32(nodes.size),
      ...[...nodes.values()].map(Image.framed),
      vu32(ordered.length),
      ...ordered.map(({ id, height, kept }) =>
        concat(
          id,
          vu64(height),
          vu32(kept.length),
          ...kept
            .toSorted(([left], [right]) => left - right)
            .map(([ordinal, operation, window]) =>
              concat(vu32(ordinal), Image.framed(operation), window),
            ),
        ),
      ),
      vu32(counts.length),
      ...counts,
      vu32(0),
    );
  }
}
