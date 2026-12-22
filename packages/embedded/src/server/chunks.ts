import { v, type Infer } from "convex/values";

import { Value } from "../client/value";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { inadmissible } from "../lib/error";
import { Limit } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import type { Chunked } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Chunked} */
export const drawnValidator = () =>
  v.object({
    seed: v.string(),
    clock: v.number(),
    upTo: v.string(),
    caller: v.boolean(),
    mac: v.string(),
  });

/** {@link Chunked} */
export const chunkValidator = () =>
  v.object({
    text: v.string(),
    chunk: v.number(),
    chunks: v.number(),
    digest: v.string(),
    drawn: v.optional(drawnValidator()),
  });
export type Chunk = Infer<ReturnType<typeof chunkValidator>>;

/** {@link Chunked} */
const DIGEST = "0".repeat(64);

/** {@link Chunked} */
const SEED = "0".repeat(32);

/** {@link Chunked} */
const UP_TO = "0".repeat(20);

/** {@link Chunked} */
export class Chunks {
  /** {@link Chunked} */
  static encode(this: void, answer: unknown, chunk: number, reserve = 0): Chunk {
    const text = JSON.stringify(Value.convexJson(answer));
    const bytes = Chunks.#utf8.encode(text);
    const digest = Hex.encode(new Hasher(Domain.CHUNK).fixed(bytes).finish());
    const room =
      LIMITS.functionResultBytes -
      DocumentSize.value({
        text: "",
        chunk: 2 ** 31,
        chunks: 2 ** 31,
        digest: DIGEST,
        drawn: { seed: SEED, clock: 2 ** 53, upTo: UP_TO, caller: true, mac: SEED },
      });
    if (reserve >= room) throw inadmissible("limitExceeded", Limit.result("", reserve));
    const starts = [0];
    for (let at = 0, budget = room - reserve; at + budget < bytes.length; budget = room) {
      at += budget;
      while (((bytes[at] ?? 0) & 0xc0) === 0x80) at -= 1;
      starts.push(at);
    }
    const from = starts[chunk];
    return {
      text:
        from === undefined
          ? ""
          : starts.length === 1
            ? text
            : Chunks.#text.decode(bytes.subarray(from, starts[chunk + 1] ?? bytes.length)),
      chunk,
      chunks: starts.length,
      digest,
    };
  }

  static readonly #utf8 = new TextEncoder();

  /** {@link Chunked} */
  static readonly #text = new TextDecoder("utf-8", { ignoreBOM: true });
}
