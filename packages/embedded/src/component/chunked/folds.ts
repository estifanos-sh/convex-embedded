/** {@link Follow}, {@link Floor} */
import { Hex } from "../../lib/digest";
import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { DocumentSize } from "../../lib/size";
import type { Edited } from "../../sequence/chunk/fold";
import type { Op } from "../../sequence/chunk/op";
import { Rank } from "../../sequence/chunk/rank";
import type { Front } from "../../sequence/chunk/slots";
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
  readonly fronts?: Uint8Array;
}

export class Folds {
  constructor(private readonly store: Store) {}

  /** {@link Floor} */
  async write(
    field: string,
    { from, version, next }: { from: Version; version: Version; next: number },
    landed: readonly Landed[],
    fronts: readonly Front[],
    { kept, bytes }: { kept: number; bytes: number },
  ): Promise<number> {
    const front = fronts.length === 0 ? undefined : Folds.#fronts(fronts);
    const shell = {
      field,
      counter: version.counter,
      part: 0,
      nonce: version.nonce,
      from,
      next,
      records: stored(new Uint8Array(0)),
    };
    const room =
      LIMITS.documentBytes - DocumentSize.measure(shell, LIMITS.longestId) - (front?.length ?? 0);
    const encoded = landed.map(Folds.#record);
    const weight = encoded.reduce((sum, record) => sum + record.length, front?.length ?? 0);
    if (weight > bytes) return kept;
    let wrote = front?.length ?? 0;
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
        ...(part > 0 || front === undefined ? {} : { fronts: stored(front) }),
      });
      part += 1;
      at = end;
    } while (at < encoded.length);
    let held = kept + wrote;
    while (held > bytes) {
      const oldest = await this.store.oldestFold(field);
      if (oldest === null || oldest.counter === version.counter) break;
      const parts = await this.store.fold(field, oldest.counter);
      for (const doc of parts) await this.store.delete("chunkFolds", doc._id);
      held -= parts.reduce((sum, doc) => sum + Folds.#size(doc), 0);
    }
    return held;
  }

  /** {@link Floor} */
  async clear(field: string): Promise<void> {
    for (const doc of await this.store.folds(field, -1))
      await this.store.delete("chunkFolds", doc._id);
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
      ...(doc.fronts === undefined ? {} : { fronts: new Uint8Array(doc.fronts) }),
    }));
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
    return doc.records.byteLength + (doc.fronts?.byteLength ?? 0);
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

  static #fronts(this: void, fronts: readonly Front[]): Uint8Array {
    const out = new Bytes();
    out.count(fronts.length);
    for (const front of fronts) {
      out.raw(front.principal);
      out.u64(BigInt(front.stamp));
    }
    return out.finish();
  }
}
