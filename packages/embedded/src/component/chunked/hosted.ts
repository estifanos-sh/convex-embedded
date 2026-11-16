/**
 * A hosted (c) run's write of a chunked field (build3.md §6, build5.md §4.2, §8): `S` is the head
 * adopted per `adopt(control version, row value)` and the hosted writer's own unfolded rows, read
 * on a stale snapshot; the write is `diff(render(S) → written)` under the field's hosted writer,
 * logged as one row past the `hosted:{field}` counter, and flagged hosted so the table pass finds
 * it. A flip of a hosted record writes a log line, never a marker: no device holds it.
 */
import type { Behind } from "../../../../../docs/spec/fields/log.yaml";
import { Fold } from "../../sequence/chunk/fold";
import { Author } from "../../sequence/chunk/key";
import { Text } from "../../sequence/chunk/text";
import type { Doc, Id } from "../server";
import { Authors } from "./authors";
import { Field, PENDING } from "./field";
import { Records } from "./records";
import { Recorded, type Snap, Snapshot } from "./snapshot";
import { type Reads, type Store, stored } from "./store";
import { type Version, Versions } from "./version";

export interface Hosted {
  readonly field: string;
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  /** The row's value before the run's write. */
  readonly value: string;
  /** The row's `embedded` entry for the field, read with `value`. */
  readonly entry?: Version;
  readonly written: string;
}

export class Hosting {
  constructor(private readonly store: Store) {}

  /** `S`'s documents on a stale snapshot: the counter, the control, every chunk, and the hosted
   * writer's dictionary entry, own rows and the maps they reach. */
  static async read(this: void, reads: Reads, field: string): Promise<Snap> {
    const recorded = new Recorded(reads);
    await recorded.hosted(field);
    const held = await Field.open(recorded, field, true);
    if (held === undefined) return recorded.snap;
    const writer = Authors.hosted(field).hex;
    const own = (await recorded.name(field, writer))?.index ?? PENDING;
    await held.all();
    for (const row of await recorded.own(field, writer))
      for (const record of Records.decode(row.records).records)
        await held.need([...record.ops, ...(record.correction ?? [])], own);
    return recorded.snap;
  }

  /** The run's row, or none, the row then written plainly, its field unstarted. `snap` stands for
   * `S` by {@link Behind}; otherwise the run reads `S` in its transaction. */
  async write(hosted: Hosted, snap?: Snap): Promise<Id<"chunkRows"> | null> {
    const counter = await this.store.hosted(hosted.field);
    const stale = snap === undefined ? undefined : new Snapshot(snap);
    const reads =
      stale !== undefined && (await Hosting.#trusts(stale, hosted, counter)) ? stale : this.store;
    const field = await Field.open(reads, hosted.field, false);
    if (field === undefined || hosted.value === hosted.written) return null;
    const writer = Authors.hosted(hosted.field).hex;
    const named = await reads.name(hosted.field, writer);
    const own = named?.index ?? PENDING;
    await field.adopted(hosted.value);
    for (const row of await reads.own(hosted.field, writer))
      for (const record of Records.decode(row.records).records) {
        const ops = [...record.ops, ...(record.correction ?? [])];
        await field.need(ops, own);
        field.apply(ops, own, field.judge(ops, own));
      }
    const view = new Text((await field.all()).flatMap((chunk) => chunk.text.segs));
    const next = { next: counter?.counter ?? 0 };
    const ops = Field.spell(
      Fold.diff("text", view, hosted.written, Author.device(own), next, field.router),
      own,
    );
    if (ops.length === 0) return null;
    if (counter === null)
      await this.store.insert("chunkHosted", { field: hosted.field, counter: next.next });
    else await this.store.patch("chunkHosted", counter._id, { counter: next.next });
    const at = counter?.counter ?? 0;
    return await this.store.insert("chunkRows", {
      field: hosted.field,
      table: hosted.table,
      ts: this.store.commit,
      seq: at,
      writer,
      counter: at,
      last: at,
      records: stored(new Records([{ counter: at, ops }]).encode()),
      hosted: true,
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
    return (
      Versions.digest(hosted.value) === control.digest ||
      Versions.equal(hosted.entry, control.version)
    );
  }
}
