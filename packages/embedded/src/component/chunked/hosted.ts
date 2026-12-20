/** {@link Reseeded} */
import type { Value } from "convex/values";

import type { Concurrency, Counter } from "../../../../../docs/spec/fields/hosted.yaml";
import type { Hold, Hosted as HostedLaw, Reseeded } from "../../../../../docs/spec/fields/log.yaml";
import { Author } from "../../sequence/chunk/author";
import type { Kind } from "../../sequence/schema";
import { equalValues } from "../../sequence/values";
import { Authors } from "./authors";
import { Field, PENDING } from "./field";
import type { Owned } from "./fold";
import { Records } from "./records";
import { Snapshot } from "./snapshot";
import { type Store, stored } from "./store";
import type { Version } from "./version";

export interface Hosted {
  readonly field: string;
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  readonly kind: Kind;
  readonly value: Value;
  readonly entry?: Version;
  readonly written: Value;
}

export class Host {
  constructor(private readonly store: Store) {}

  /** {@link HostedLaw} {@link Reseeded} */
  static async fresh(this: void, field: string, kind: Kind, value: Value): Promise<Value> {
    const reads = new Snapshot(Snapshot.born(field, new Authors(field).hosted.hex, 0n));
    const place = { field, table: "", rowId: "", name: "" };
    const opened = Field.seeded(reads, Field.first(place, kind, value), kind, value);
    await opened.adopted(value);
    await opened.lay();
    return await opened.spliced(value);
  }

  /** {@link HostedLaw} {@link Hold}, {@link Counter} {@link Concurrency} */
  async write(hosted: Hosted): Promise<"unchanged" | Owned> {
    if (equalValues(hosted.value, hosted.written)) return "unchanged";
    const counter = await this.store.hosted(hosted.field);
    const opened = await Field.open(this.store, hosted.field, hosted.kind, {
      kind: "value",
      value: hosted.value,
    });
    const place = { field: hosted.field, table: "", rowId: "", name: "" };
    const field =
      opened ??
      Field.seeded(
        this.store,
        Field.first(place, hosted.kind, hosted.value),
        hosted.kind,
        hosted.value,
      );
    await field.adopted(hosted.value);
    await field.lay();
    await field.all();
    const hoster = new Authors(hosted.field).hosted;
    const writer = hoster.hex;
    const own = (await this.store.name(hosted.field, writer))?.index ?? PENDING;
    const next = { next: counter?.counter ?? 0 };
    const ops = Field.spell(field.diff(hosted.written, Author.device(own), hoster.tie, next), own);
    if (ops.length === 0) return "unchanged";
    const at = counter?.counter ?? 0;
    const moved = Math.max(next.next, at + 1);
    if (counter === null)
      await this.store.insert("chunkHosted", { field: hosted.field, counter: moved });
    else await this.store.patch("chunkHosted", counter._id, { counter: moved });
    const records = stored(new Records([{ counter: at, record: at, ops }]).encode(writer));
    return opened !== undefined
      ? { writer, records, pair: { control: field.control.version } }
      : { writer, records, seed: field.control.seed };
  }
}
