/**
 * {@link Prepared}: a record that adds list items, judged as `component/chunked/push.ts` prepares it and
 * `server/replays.ts` judges it. A device's held list of objects (`parts.doc`'s shape) takes a
 * whole rewrite of `n` and `10n` items, then an append over them, its ops minted as the device
 * mints them and applied to the deployment's field over the oracle's versioned store; the replayed
 * handler writes what the device's handler wrote, items new without an `_id`. Each record is
 * applied when the write's digest is `render(S + ops)`'s or its unminted form's, and is logged as
 * sent: counts the records each judge applies and the bytes the log row's records take, the
 * replaced record's (ops and correction) beside them, against the 1 MiB a document holds.
 */
import type { Value } from "convex/values";

import { Addressed } from "../../src/component/chunked/addressed";
import { Field } from "../../src/component/chunked/field";
import { ConvexReads } from "../../src/component/chunked/reads";
import { Records, writerTie } from "../../src/component/chunked/records";
import { digest } from "../../src/component/chunked/version";
import { Lineage } from "../../src/component/sequenced/lineage";
import { Hex } from "../../src/lib/digest";
import { LIMITS } from "../../src/lib/limits";
import { record } from "../../src/lib/record";
import { Author } from "../../src/sequence/chunk/author";
import { Writer } from "../../src/sequence/writer";
import type { Kind } from "../../src/sequence/schema";
import { Unminted } from "../../src/server/unminted";
import { type Ctx, Versions } from "../oracle/store";
import type { Prepared } from "../../../../docs/spec/fields/log.yaml";
import type { Opaque } from "../../../../docs/spec/fields/kinds.yaml";

const PLACE = { table: "parts", rowId: "parts:1", name: "doc" };
const SHAPE: Kind = {
  kind: "map",
  fields: [["items", { kind: "list", item: { kind: "map", fields: [] } }]],
};
const WIDTH = 8000;

interface Judged {
  /** Records the digest of `render(S + ops)` alone applies. */
  readonly rendered: number;
  /** Records the digest of `render(S + ops)` or its unminted form applies. */
  readonly applied: number;
  /** The largest log row's records, as the record applies. */
  readonly bytes: number;
  /** The largest log row's records, as the record is replaced by its correction. */
  readonly replaced: number;
  /** Appends written with a held sibling's `_id` copied onto the new item that either digest
   * judges applied: none, for the copy keeps an `_id` the unminted form drops ({@link Opaque}). */
  readonly copied: number;
}

const items = (count: number, fill: number) =>
  Array.from({ length: count }, (_, at) => ({ n: Array.from({ length: WIDTH }, () => fill + at) }));

export class UnmintedCheck {
  static async run(count: number): Promise<Judged> {
    const own = 0;
    const writer = Hex.encode(Writer.replica("0123456789abcdef0123456789abcdef").bytes);
    const tie = writerTie(writer);
    const store = new Versions();
    const reads = (ctx: Ctx): ConvexReads => Reflect.construct(ConvexReads, [ctx]);
    const field = Lineage.ref(PLACE.table, PLACE.rowId, PLACE.name);
    const seed: Value = {};
    return await store.read(0, async (ctx) => {
      const opened = Field.seeded(
        reads(ctx),
        Field.first({ field, ...PLACE }, SHAPE, seed),
        SHAPE,
        seed,
      );
      await opened.all();
      const judged = { rendered: 0, applied: 0, bytes: 0, replaced: 0, copied: 0 };
      const counter = { next: 0 };
      const rewrite: Value = { items: items(count, 1) };
      const writes = [
        () => rewrite,
        (read: Value): Value => {
          const held = record(read)?.items;
          return { items: [...(Array.isArray(held) ? held : []), ...items(1, 2)] };
        },
      ];
      for (const [at, write] of writes.entries()) {
        const read = await opened.render();
        const written = write(read);
        const ops = Addressed.decode(
          Addressed.encode(
            Field.spell(opened.diff(written, Author.device(own), tie, counter), own),
            tie,
          ),
          tie,
        );
        await opened.apply(ops, own, await opened.judge(ops, own));
        const expected = await opened.render();
        const unminted = new Unminted(SHAPE, read).written(expected);
        const wrote = digest(written);
        if (wrote === digest(expected)) judged.rendered += 1;
        if (wrote === digest(expected) || (unminted !== undefined && wrote === digest(unminted)))
          judged.applied += 1;
        const held = record(read)?.items;
        const sibling = Array.isArray(held) ? record(held[0])?._id : undefined;
        const appended = record(written)?.items;
        if (at > 0 && typeof sibling === "string" && Array.isArray(appended)) {
          const copy = digest({
            items: appended.map((item, place) =>
              place === appended.length - 1 ? { ...record(item), _id: sibling } : item,
            ),
          });
          if (copy === digest(expected) || (unminted !== undefined && copy === digest(unminted)))
            judged.copied += 1;
        }
        const correction = Field.spell(
          await opened.correction(expected, written, Author.deployment(own), tie, {
            next: counter.next,
          }),
          own,
        );
        const counted = at + 1;
        judged.bytes = Math.max(
          judged.bytes,
          new Records([{ counter: counted, record: counted, ops }]).encode(writer).byteLength,
        );
        judged.replaced = Math.max(
          judged.replaced,
          new Records([{ counter: counted, record: counted, ops, correction }]).encode(writer)
            .byteLength,
        );
      }
      return judged;
    });
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = 1;
    const [at, atM] = [await UnmintedCheck.run(n), await UnmintedCheck.run(12 * n)];
    const pass =
      at.applied === 2 &&
      atM.applied === 2 &&
      at.copied === 0 &&
      atM.copied === 0 &&
      atM.bytes <= LIMITS.documentBytes - 4096;
    return {
      lines: [
        `unminted: ${n} items: ${at.applied} of 2 applied (${at.rendered} by render alone), records ${at.bytes} B, replaced ${at.replaced} B, copied-id appends applied ${at.copied}`,
        `unminted: ${12 * n} items: ${atM.applied} of 2 applied (${atM.rendered} by render alone), records ${atM.bytes} B, replaced ${atM.replaced} B, copied-id appends applied ${atM.copied}`,
        `gate ${JSON.stringify({ item: "Prepared", gate: "a record adding list items applies as authored (TS)", unit: "records applied", n, m: 12 * n, at: at.applied, atM: atM.applied, bound: "every record, its log row under a document", pass })}`,
      ],
      flat: pass,
    };
  }
}
