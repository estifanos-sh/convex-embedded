/**
 * A hosted (c) run's write of a chunked field (build3.md §6, build5.md §4.2, §8): `S` is the head
 * adopted per `adopt(control version, row value)` and the hosted writer's own unfolded rows, read
 * on the run's snapshot; the write is `diff(render(S) → written)` under the field's hosted writer,
 * logged as one row past the `hosted:{field}` counter, and flagged hosted so the table pass finds
 * it. A flip of a hosted record writes a log line, never a marker: no device holds it.
 */
import { Fold } from "../../sequence/chunk/fold";
import { Author } from "../../sequence/chunk/key";
import { Text } from "../../sequence/chunk/text";
import type { Id } from "../server";
import { Authors } from "./authors";
import { Field, PENDING } from "./field";
import { Records } from "./records";
import { type Store, stored } from "./store";

export interface Hosted {
  readonly field: string;
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  /** The row's value before the run's write. */
  readonly value: string;
  readonly written: string;
}

export class Hosting {
  constructor(private readonly store: Store) {}

  async write(hosted: Hosted): Promise<Id<"chunkRows"> | null> {
    const field = await Field.open(this.store, hosted.field, false);
    if (field === undefined || hosted.value === hosted.written) return null;
    const writer = Authors.hosted(hosted.field).hex;
    const named = await this.store.name(hosted.field, writer);
    const own = named?.index ?? PENDING;
    await field.adopted(hosted.value);
    for (const row of await this.store.own(hosted.field, writer))
      for (const record of Records.decode(row.records).records) {
        const ops = [...record.ops, ...(record.correction ?? [])];
        await field.need(ops, own);
        field.apply(ops, own, field.judge(ops, own));
      }
    const view = new Text((await field.all()).flatMap((chunk) => chunk.text.segs));
    const counter = await this.store.hosted(hosted.field);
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
}
