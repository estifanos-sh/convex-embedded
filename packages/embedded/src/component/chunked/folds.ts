/** {@link Follow}, {@link Floor} */
import { Hex } from "../../lib/digest";
import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { DocumentSize } from "../../lib/size";
import type { Chunk } from "../../sequence/chunk/codec";
import type { Edited } from "../../sequence/chunk/fold";
import type { Op } from "../../sequence/chunk/op";
import { Rank } from "../../sequence/chunk/rank";
import type { Doc } from "../server";
import { Addressed } from "./addressed";
import { writerTie } from "./records";
import { type Store, stored } from "./store";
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

export class Folds {
  constructor(private readonly store: Store) {}

  /** {@link Floor} */
  async write(
    field: string,
    {
      from,
      version,
      next,
      digest,
      entries,
    }: { from: Version; version: Version; next: number; digest: string; entries: Uint8Array },
    landed: readonly Landed[],
    { kept, weight }: { kept: number; weight: number },
  ): Promise<number> {
    const shell = {
      field,
      counter: version.counter,
      part: 0,
      nonce: version.nonce,
      from,
      digest,
      next,
      records: stored(new Uint8Array(0)),
      entries: stored(entries),
    };
    const room = LIMITS.documentBytes - DocumentSize.measure(shell, LIMITS.longestId);
    const encoded = landed.map(Folds.#record);
    const applied = encoded.reduce((sum, record) => sum + record.length, 0);
    if (applied > weight) return kept;
    let wrote = 0;
    let part = 0;
    let at = 0;
    do {
      const out = new Bytes();
      let end = at;
      let size = 0;
      while (end < encoded.length) {
        const length = encoded[end]?.length ?? 0;
        if (end > at && size + length + 8 > room) break;
        size += length;
        end += 1;
      }
      out.count(end - at);
      for (const record of encoded.slice(at, end)) out.raw(record);
      const records = out.finish();
      wrote += records.length;
      await this.store.insert("chunkFolds", {
        ...shell,
        part,
        records: stored(records),
        ...(part === 0 ? {} : { entries: stored(Folds.entries([])) }),
      });
      part += 1;
      at = end;
    } while (at < encoded.length);
    let held = kept + wrote;
    if (held <= weight) return held;
    let oldest: Doc<"chunkFolds"> | undefined;
    for await (const doc of this.store.kept(field)) {
      oldest = doc;
      break;
    }
    if (oldest === undefined || oldest.counter === version.counter) return held;
    await this.store.delete("chunkFolds", oldest._id);
    held -= Folds.#size(oldest);
    for await (const doc of this.store.kept(field, oldest)) {
      await this.store.delete("chunkFolds", doc._id);
      held -= Folds.#size(doc);
    }
    return held;
  }

  /** {@link Floor} */
  async clear(field: string): Promise<void> {
    for (const doc of await this.store.folds(field, -1))
      await this.store.delete("chunkFolds", doc._id);
  }

  /** {@link Patch} */
  static rendered(
    this: void,
    docs: readonly Doc<"chunkFolds">[],
    head: Pick<Doc<"chunkHeads">, "version" | "digest">,
    seed: string,
  ): Version | undefined {
    if (head.digest === seed) return head.version;
    let at: Version | undefined;
    for (const doc of docs) if (doc.part === 0 && doc.digest === seed) at = doc.from;
    return at;
  }

  /** {@link Follow} */
  static reached(
    this: void,
    docs: readonly Doc<"chunkFolds">[],
    version: Version,
    to: Version,
  ): Folded[] | undefined {
    let at = version;
    for (const doc of docs) {
      if (doc.part > 0 && doc.counter === at.counter && doc.nonce === at.nonce) continue;
      if (doc.from.counter !== at.counter || doc.from.nonce !== at.nonce) return undefined;
      at = { counter: doc.counter, nonce: doc.nonce };
    }
    if (at.counter !== to.counter || at.nonce !== to.nonce || sameVersion(at, version))
      return undefined;
    return docs.map((doc) => ({
      counter: doc.counter,
      nonce: doc.nonce,
      next: doc.next,
      records: new Uint8Array(doc.records),
      entries: new Uint8Array(doc.entries),
    }));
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
  static decode(this: void, records: Uint8Array): Landed[] {
    const reader = new Reader(records);
    const landed: Landed[] = [];
    for (let left = reader.count(); left > 0; left -= 1) {
      const writer = Hex.encode(reader.bytes());
      const index = reader.count();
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
    for (const record of parts.flatMap((part) => Folds.decode(part))) {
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
              for (const item of op.items) back.push({ kind: "drop", id: item.id, spans: [] });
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

  static #size(this: void, doc: Doc<"chunkFolds">): number {
    return doc.records.byteLength;
  }

  static #record(this: void, landed: Landed): Uint8Array {
    const writer = Hex.decode(landed.writer);
    if (writer === undefined)
      throw new EmbeddedInvariantError("chunked: a folded record's writer is not a writer");
    const out = new Bytes();
    out.bytes(writer);
    out.count(landed.index);
    out.i64(landed.counter);
    out.bytes(Addressed.encode(landed.ops, writerTie(landed.writer)));
    out.bool(landed.rank !== undefined);
    landed.rank?.write(out);
    return out.finish();
  }
}
