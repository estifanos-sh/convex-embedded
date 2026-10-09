import { vu32, vu64 } from "../../merge/bytes";
import { decodeOperationText, idText, operationOrdinal } from "../../merge/frame";
import { unbinary } from "../../merge/identity";
import { Held } from "./held";
import { Key, TAG } from "./key";
import { Order } from "./order";
import { Finding } from "./tree";

/** The leading byte of an image: `crates/merge/src/image.rs` `IMAGE_TAG`. */
const IMAGE_TAG = 0x03;
/** Each record's leading byte, as `crates/merge/src/image.rs` reads it; `end` closes the image. */
const RECORD = {
  end: 0x00,
  fact: 0x01,
  context: 0x02,
  node: 0x03,
  kept: 0x04,
  count: 0x05,
} as const;

/** Where an entry's records resume: the operation it holds, and how many of its pieces are written. */
export interface Resume {
  readonly held: number;
  readonly piece: number;
}

/** A placed group as a witness resolves it: its writer, counter, height, and the context it stood on. */
export interface Fact {
  readonly actor: Uint8Array;
  readonly counter: bigint;
  readonly height: bigint;
  /** The root of the context the group stood on; absent for a group that stood on nothing. */
  readonly cut?: Uint8Array;
}

/** A context as a store files it: its root, and its trie's summary. */
export type Filed = readonly [root: Uint8Array, summary: Uint8Array];

/** What resolving a witness reads beyond an image: facts, their contexts, and those tries' nodes. */
export interface Learned {
  readonly facts: readonly Fact[];
  readonly contexts: readonly Filed[];
  readonly nodes: readonly Uint8Array[];
}

/**
 * A state image: what a field holds at a fold cut, for a device to install instead of replaying the
 * history behind it. Written from the arena's values index alone, so it costs what the field holds
 * and its writers, never its history. It is a stream of records, each spelled here on its own, so
 * a build writes it a bounded slice at a time; `crates/merge/src/image.rs` reads it, orders its
 * records and documents the bytes.
 */
export class Image {
  /** The parts as one buffer, copied once; an image's parts are too many to spread as arguments. */
  static join(this: void, parts: readonly Uint8Array[]): Uint8Array {
    let length = 0;
    for (const part of parts) length += part.length;
    const output = new Uint8Array(length);
    let at = 0;
    for (const part of parts) {
      output.set(part, at);
      at += part.length;
    }
    return output;
  }

  /** `bytes` behind its length, as parts of the encoding. */
  static #framed(this: void, bytes: Uint8Array): Uint8Array[] {
    return [vu32(bytes.length), bytes];
  }

  /** An operation id as its twenty-six bytes. */
  static operation(this: void, id: string): Uint8Array {
    const bytes = decodeOperationText(id);
    if (bytes === undefined) throw new Finding(`arena operation ${idText(id)} is malformed`);
    return bytes;
  }

  static #facts(facts: readonly Fact[]): Uint8Array[] {
    return [
      vu32(facts.length),
      ...facts.flatMap((fact) => [
        fact.actor,
        vu64(fact.counter),
        vu64(fact.height),
        ...(fact.cut === undefined ? [Uint8Array.of(0x00)] : [Uint8Array.of(0x01), fact.cut]),
      ]),
    ];
  }

  static #contexts(contexts: readonly Filed[]): Uint8Array[] {
    return [
      vu32(contexts.length),
      ...contexts.flatMap(([root, summary]) => [root, ...Image.#framed(summary)]),
    ];
  }

  static #nodes(nodes: readonly Uint8Array[]): Uint8Array[] {
    return [vu32(nodes.length), ...nodes.flatMap(Image.#framed)];
  }

  /** What a frame's witness names below a cut, as `merge::image::Learned` reads it. */
  static learned(this: void, learned: Learned): Uint8Array {
    return Image.join([
      ...Image.#facts(learned.facts),
      ...Image.#contexts(learned.contexts),
      ...Image.#nodes(learned.nodes),
    ]);
  }

  /** An image's opening: its tag and its field's lineage, before every record. */
  static head(this: void, lineage: Uint8Array): Uint8Array {
    return Image.join([Uint8Array.of(IMAGE_TAG), lineage]);
  }

  /** The byte closing an image, after every record. */
  static readonly end = Uint8Array.of(RECORD.end);

  /** One actor's latest group in the image's clock. */
  static fact(this: void, fact: Fact): Uint8Array {
    return Image.join([Uint8Array.of(RECORD.fact), ...Image.#facts([fact]).slice(1)]);
  }

  /** A context the clock's facts stand on, as the store files it. */
  static context(this: void, root: Uint8Array, summary: Uint8Array): Uint8Array {
    return Image.join([Uint8Array.of(RECORD.context), root, ...Image.#framed(summary)]);
  }

  /** One branch body of a context's trie. */
  static node(this: void, body: Uint8Array): Uint8Array {
    return Image.join([Uint8Array.of(RECORD.node), ...Image.#framed(body)]);
  }

  /**
   * The records one entry of the arena's values index carries, as units a build can stop between:
   * a count's sum, each operation it holds kept inline, and for an operation kept in pieces its
   * record's head with its first piece, then each later piece, its window after the last. Each
   * unit names where the entry resumes after it, so a slot holding many large contributions is
   * written over as many steps as it takes. An entry of the order, or a piece, carries none: the
   * operation that owns a piece carries it.
   */
  static async *entry(
    this: void,
    key: string,
    payload: Uint8Array,
    from: Resume,
    piece: (key: string) => Promise<Uint8Array | undefined>,
  ): AsyncGenerator<{ readonly bytes: Uint8Array; readonly next: Resume | undefined }> {
    const tag = Key.tag(key);
    if (tag === TAG.count) {
      const container = Key.container(key);
      const bytes = Image.join([
        Uint8Array.of(RECORD.count),
        ...(container === null
          ? [Uint8Array.of(0x00)]
          : [Uint8Array.of(0x01), unbinary(container)]),
        ...Image.#framed(payload),
      ]);
      yield { bytes, next: undefined };
      return;
    }
    if (tag === TAG.piece || Order.tags.has(tag)) return;
    const held = Held.decode(payload);
    for (let index = from.held; index < held.length; index += 1) {
      const operation = held[index];
      if (operation === undefined) break;
      const after = index + 1 < held.length ? { held: index + 1, piece: 0 } : undefined;
      // The image spells an absent window `0`, and a frozen one as the arena keeps it.
      const window = operation.window ?? Uint8Array.of(0x00);
      const head = (length: number) => [
        Uint8Array.of(RECORD.kept),
        Image.operation(operation.id).subarray(0, 24),
        vu64(operation.height),
        vu32(operationOrdinal(operation.id)),
        vu32(length),
      ];
      if (operation.pieces === 0) {
        yield {
          bytes: Image.join([...head(operation.bytes.length), operation.bytes, window]),
          next: after,
        };
        continue;
      }
      const keys = operation.kept;
      const read = async (at: number) => {
        const bytes = await piece(keys[at] ?? "");
        if (bytes === undefined)
          throw new Finding(`arena operation ${operation.id} is missing a piece`);
        return bytes;
      };
      const start = index === from.held ? from.piece : 0;
      for (let at = start; at < keys.length; at += 1) {
        const bytes = await read(at);
        const last = at + 1 === keys.length;
        const parts = [bytes, ...(last ? [window] : [])];
        // Every piece but the last is as long as the first, so the first and the last give the
        // operation's length before its bytes are written.
        if (at === 0)
          parts.unshift(
            ...head(
              (keys.length - 1) * bytes.length +
                (last ? bytes : await read(keys.length - 1)).length,
            ),
          );
        yield { bytes: Image.join(parts), next: last ? after : { held: index, piece: at + 1 } };
      }
    }
  }
}
