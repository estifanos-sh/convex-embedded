/** {@link Follow}, {@link Floor} */
import { Hex } from "../../lib/digest";
import { EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Chunk } from "../../sequence/chunk/codec";
import type { Edited } from "../../sequence/chunk/fold";
import type { Op } from "../../sequence/chunk/op";
import { Dropped } from "../../sequence/chunk/dropped";
import { Rank } from "../../sequence/chunk/rank";
import type { Router } from "../../sequence/chunk/router";
import type { Kind } from "../../sequence/schema";
import { Addressed } from "./addressed";
import { Later } from "./later";
import { writerTie } from "./records";
import { type Fields, stored } from "./store";
import { type Version, sameVersion } from "./version";
import type { Follow } from "../../../../../docs/spec/fields/log.yaml";
import type { Floor } from "../../../../../docs/spec/fields/merge.yaml";
import type { Patch } from "../../../../../docs/spec/mutations/revisions.yaml";

export interface Landed {
  readonly writer: string;
  readonly index: number;
  readonly counter: number;
  readonly ops: readonly Edited[];
  readonly rank?: Rank;
}

/** {@link Follow} */
export interface Applied extends Landed {
  readonly whole: boolean;
}

/** {@link Patch} */
export interface Undone {
  readonly index: number;
  readonly edits: readonly Edited[];
}

export interface Folded {
  readonly counter: number;
  readonly nonce: string;
  readonly next: number;
  readonly records: Uint8Array;
  /** {@link Follow} */
  readonly entries: Uint8Array;
}

/** {@link Floor} */
interface Kept {
  readonly nonce: string;
  /** {@link Patch} */
  readonly digest: string;
  readonly next: number;
  readonly entries: Uint8Array;
  readonly records: Uint8Array;
  /** {@link Follow} */
  readonly whole: boolean;
}

type Head = Pick<Fields<"chunkHeads">, "version" | "digest" | "folds">;

/** {@link Floor} */
export class Folds {
  private constructor(
    private readonly head: Head,
    private readonly kept: readonly Kept[],
  ) {}

  /** {@link Floor} */
  static decode(this: void, head: Head): Folds {
    const kept: Kept[] = [];
    const reader = new Reader(new Uint8Array(head.folds ?? new ArrayBuffer(0)));
    while (!reader.done)
      kept.push({
        nonce: Hex.encode(reader.bytes()),
        digest: Hex.encode(reader.bytes()),
        next: reader.u32(),
        entries: reader.bytes(),
        records: reader.bytes(),
        whole: reader.bool(),
      });
    return new Folds(head, kept);
  }

  /** {@link Floor} */
  keep(
    {
      landed,
      ...fold
    }: Omit<Kept, "nonce" | "records"> & {
      readonly landed: readonly Applied[];
    },
    { weight, room }: { readonly weight: number; readonly room: number },
  ): ArrayBuffer | undefined {
    const records = new Bytes();
    records.count(landed.length);
    for (const each of landed) records.raw(Folds.#record(each));
    const folds = [
      ...this.kept,
      {
        ...fold,
        nonce: this.head.version.nonce,
        records: records.finish(),
        whole: fold.whole && landed.every(({ whole }) => whole),
      },
    ];
    const encoded: Uint8Array[] = [];
    let bytes = 0;
    for (const each of folds.reverse()) {
      const fold = Folds.#encode(each);
      bytes += fold.length;
      if (bytes > room || (encoded.length > 0 && bytes > weight)) break;
      encoded.push(fold);
    }
    if (encoded.length === 0) return undefined;
    const out = new Bytes();
    for (const fold of encoded.reverse()) out.raw(fold);
    return stored(out.finish());
  }

  /** {@link Patch} */
  rendered(seed: string): Version | undefined {
    if (this.head.digest === seed) return this.head.version;
    for (let at = this.kept.length - 1; at >= 0; at -= 1)
      if (this.kept[at]?.digest === seed) return this.#from(at);
    return undefined;
  }

  /** {@link Follow} */
  handed(version: Version, router: Router, kind: Kind): Folded[] | undefined {
    const at = this.#at(version);
    if (at === undefined) return undefined;
    const later = new Later(router, kind);
    for (let next = this.kept.length - 1; next >= at; next -= 1) {
      const fold = this.kept[next];
      if (fold?.whole !== true) return undefined;
      for (const landed of Folds.#landed(fold.records).reverse())
        if (!later.leaves(landed)) return undefined;
    }
    return this.#past(at);
  }

  /** {@link Patch} */
  since(version: Version): Folded[] | undefined {
    const at = this.#at(version);
    return at === undefined ? undefined : this.#past(at);
  }

  #at(version: Version): number | undefined {
    const at = this.kept.length - (this.head.version.counter - version.counter);
    return at < this.kept.length && sameVersion(this.#from(at), version) ? at : undefined;
  }

  #past(at: number): Folded[] {
    return this.kept.slice(at).flatMap(({ next, entries, records }, past) => {
      const to = this.#from(at + past + 1);
      return to === undefined ? [] : [{ ...to, next, entries, records }];
    });
  }

  #from(at: number): Version | undefined {
    const { version } = this.head;
    if (at === this.kept.length) return version;
    const fold = this.kept[at];
    return fold === undefined
      ? undefined
      : { counter: version.counter - this.kept.length + at, nonce: fold.nonce };
  }

  static #encode(this: void, fold: Kept): Uint8Array {
    const out = new Bytes();
    out.bytes(Folds.#hex(fold.nonce));
    out.bytes(Folds.#hex(fold.digest));
    out.u32(fold.next);
    out.bytes(fold.entries);
    out.bytes(fold.records);
    out.bool(fold.whole);
    return out.finish();
  }

  static #hex(this: void, text: string): Uint8Array {
    const bytes = Hex.decode(text);
    if (bytes === undefined)
      throw new EmbeddedInvariantError("chunked: a kept fold names no writer, nonce or digest");
    return bytes;
  }

  /** {@link Follow} */
  static entries(this: void, chunks: readonly Chunk[]): Uint8Array {
    const out = new Bytes();
    out.count(chunks.length);
    for (const chunk of chunks) {
      out.u32(chunk.inc);
      out.u32(chunk.text.chars);
    }
    return out.finish();
  }

  /** {@link Follow} */
  static #landed(this: void, records: Uint8Array): Landed[] {
    const reader = new Reader(records);
    const landed: Landed[] = [];
    for (let left = reader.count(); left > 0; left -= 1) {
      const writer = Hex.encode(reader.bytes());
      const index = reader.u32();
      const counter = reader.i64();
      const ops = Addressed.decode(reader.bytes(), writerTie(writer));
      const rank = reader.bool() ? Rank.read(reader) : undefined;
      landed.push({ writer, index, counter, ops, ...(rank === undefined ? {} : { rank }) });
    }
    reader.finish();
    return landed;
  }

  /** {@link Patch} */
  static undone(this: void, parts: readonly Uint8Array[], writer: string): Undone[] | undefined {
    const undone: Undone[] = [];
    for (const record of parts.flatMap((part) => Folds.#landed(part))) {
      if (record.writer === writer) continue;
      const edits: Edited[] = [];
      for (const { address, ops } of record.ops) {
        const back: Op[] = [];
        for (const op of ops)
          switch (op.kind) {
            case "insert":
              back.push({ kind: "delete", spans: op.spans });
              break;
            case "put":
            case "nest":
              back.push({
                kind: "drop",
                items: new Dropped(op.items.map((item) => item.id)),
                spans: [],
              });
              break;
            case "delete":
            case "drop":
              break;
            default:
              return undefined;
          }
        if (back.length > 0) edits.push({ address, ops: back });
      }
      if (edits.length > 0) undone.push({ index: record.index, edits });
    }
    return undone;
  }

  static #record(this: void, landed: Landed): Uint8Array {
    const out = new Bytes();
    out.bytes(Folds.#hex(landed.writer));
    out.u32(landed.index);
    out.i64(landed.counter);
    out.bytes(Addressed.encode(landed.ops, writerTie(landed.writer)));
    out.bool(landed.rank !== undefined);
    landed.rank?.write(out);
    return out.finish();
  }
}
