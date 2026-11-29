/**
 * A hosted (c) run's write of a chunked field (build3.md §6, build5.md §4.2, §8): `S` is the head
 * adopted per `adopt(control version, row value)` and the hosted writer's own unfolded rows, read
 * on a stale snapshot; the write is `diff(render(S) → written)` under the field's hosted writer,
 * logged as one row past the `hosted:{field}` counter, and flagged hosted so the table pass finds
 * it. A flip of a hosted record writes a log line, never a marker: no device holds it.
 */
import type { Value } from "convex/values";

import type { Behind } from "../../../../../docs/spec/fields/log.yaml";
import { Author } from "../../sequence/chunk/key";
import type { Kind } from "../../sequence/schema";
import { Values } from "../../sequence/values";
import type { Doc, Id } from "../server";
import { Authors } from "./authors";
import { Field, PENDING } from "./field";
import { Records } from "./records";
import { Recorded } from "./recorded";
import { type Snap, Snapshot } from "./snapshot";
import { type Reads, type Store, stored } from "./store";
import { type Version, sameVersion, digest } from "./version";

export interface Hosted {
  readonly field: string;
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  readonly kind: Kind;
  /** The row's value before the run's write. */
  readonly value: Value;
  /** The row's `embedded` entry for the field, read with `value`. */
  readonly entry?: Version;
  readonly written: Value;
}

export class Hosting {
  constructor(private readonly store: Store) {}

  /** `S`'s documents on a stale snapshot: the counter and every document {@link Hosting.write}'s
   * `S` reads for `value`, read the way it reads them. A {@link Snapshot} answers a document it did
   * not keep as absent, so a read that reached fewer would leave the write a document unstored. */
  static async read(
    this: void,
    reads: Reads,
    field: string,
    kind: Kind,
    value: Value,
  ): Promise<Snap> {
    const recorded = new Recorded(reads);
    await recorded.hosted(field);
    await Hosting.#stand(recorded, field, kind, value);
    return recorded.snap;
  }

  /** `S` adopted per `value` with the hosted writer's own rows applied, every document read: none
   * when the field is unstarted. */
  static async #stand(
    this: void,
    reads: Reads,
    field: string,
    kind: Kind,
    value: Value,
  ): Promise<{ readonly field: Field; readonly own: number } | undefined> {
    const opened = await Field.open(reads, field, kind);
    if (opened === undefined) return undefined;
    const writer = new Authors(field).hosted.hex;
    const own = (await reads.name(field, writer))?.index ?? PENDING;
    await opened.adopted(value);
    for (const row of await reads.own(field, writer))
      for (const record of Records.decode(row.records, row.writer).records) {
        const ops = [...record.ops, ...(record.correction ?? [])];
        await opened.need(ops, own);
        await opened.apply(ops, own, await opened.judge(ops, own));
      }
    await opened.all();
    return { field: opened, own };
  }

  /** The run's row, or none, the row then written plainly, its field unstarted. `snap` stands for
   * `S` by {@link Behind}; otherwise the run reads `S` in its transaction. */
  async write(hosted: Hosted, snap?: Snap): Promise<Id<"chunkRows"> | null> {
    const counter = await this.store.hosted(hosted.field);
    const stale = snap === undefined ? undefined : new Snapshot(snap);
    const reads =
      stale !== undefined && (await Hosting.#trusts(stale, hosted, counter)) ? stale : this.store;
    if (Values.equal(hosted.value, hosted.written)) return null;
    const stood = await Hosting.#stand(reads, hosted.field, hosted.kind, hosted.value);
    if (stood === undefined) return null;
    const { field, own } = stood;
    const hoster = new Authors(hosted.field).hosted;
    const writer = hoster.hex;
    const next = { next: counter?.counter ?? 0 };
    const ops = Field.spell(field.diff(hosted.written, Author.device(own), hoster.tie, next), own);
    if (ops.length === 0) return null;
    if (counter === null)
      await this.store.insert("chunkHosted", { field: hosted.field, counter: next.next });
    else await this.store.patch("chunkHosted", counter._id, { counter: next.next });
    const at = counter?.counter ?? 0;
    return await this.store.insert("chunkRows", {
      field: hosted.field,
      ts: this.store.commit,
      seq: at,
      writer,
      records: stored(new Records([{ counter: at, ops }]).encode(writer)),
      hosted: hosted.table,
    });
  }

  static async #trusts(
    stale: Snapshot,
    hosted: Hosted,
    counter: Doc<"chunkHosted"> | null,
  ): Promise<boolean> {
    if (((await stale.hosted(hosted.field))?.counter ?? 0) !== (counter?.counter ?? 0))
      return false;
    const control = await stale.head(hosted.field);
    if (control === null) return hosted.entry === undefined;
    return digest(hosted.value) === control.digest || sameVersion(hosted.entry, control.row);
  }
}
