/** {@link Reseeded} */
import { v, type Value } from "convex/values";

import type { Concurrency, Counter } from "../../../../../docs/spec/fields/hosted.yaml";
import type { Hold, Hosted as HostedLaw, Reseeded } from "../../../../../docs/spec/fields/log.yaml";
import type { HeldWrite } from "../../server/ran";
import { Unminted } from "../../server/unminted";
import { hostedError } from "../../lib/error";
import { Author } from "../../sequence/chunk/author";
import { emptyValue, unnamedValue } from "../../sequence/schema";
import type { Kind } from "../../sequence/schema";
import { equalValues } from "../../sequence/values";
import { Authors } from "./authors";
import { Field, PENDING, type Stored } from "./field";
import { Folder, type Owned } from "./fold";
import { type Held, heldValidator } from "./holder";
import { ensureKind } from "./kind";
import { Records } from "./records";
import { ConvexStore, type Store, stored } from "./store";
import type { Version } from "./version";
import { Lineage } from "../sequenced/lineage";
import type { MutationCtx } from "../server";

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

  /** {@link HostedLaw} {@link Hold}, {@link Counter} {@link Concurrency} */
  async write(hosted: Hosted, read: Stored | null): Promise<"unchanged" | Owned> {
    if (equalValues(hosted.value, hosted.written)) return "unchanged";
    const opened = await Field.open(
      this.store,
      hosted.field,
      hosted.kind,
      { kind: "value", value: hosted.value },
      read,
    );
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
    if (opened !== undefined) await field.lay();
    /** docs/spec/fields/kinds.yaml, Opaque */
    const written = unnamedValue(hosted.kind, hosted.value)
      ? new Unminted(hosted.kind, hosted.value).named(hosted.written, await field.render())
      : hosted.written;
    const hoster = new Authors(hosted.field).hosted;
    const writer = hoster.hex;
    const own = read?.hosted?.index ?? PENDING;
    const at = read?.hosted?.counter ?? 0;
    const next = { next: at };
    const ops = Field.spell(
      await field.correction(hosted.value, written, Author.device(own), hoster.tie, next),
      own,
    );
    if (ops.length === 0) return "unchanged";
    const counter = Math.max(next.next, at + 1);
    const records = stored(new Records([{ counter: at, record: at, ops }]).encode(writer));
    return opened !== undefined
      ? { writer, records, counter, pair: { control: field.control.version } }
      : { writer, records, counter, seed: field.control.seed };
  }
}

export type HostedField =
  | "unchanged"
  | {
      folded: Held;
      row: { writer: string; index: number; records: ArrayBuffer };
    };

export const hostedFieldValidator = () =>
  v.union(
    v.literal("unchanged"),
    v.object({
      folded: heldValidator(v.optional(v.any())),
      row: v.object({ writer: v.string(), index: v.number(), records: v.bytes() }),
    }),
  );

const ref = ({ table, rowId, field }: HeldWrite): string => Lineage.ref(table, rowId, field);

/** docs/spec/principles.yaml, Cost */
export const hostedStore = (ctx: MutationCtx, writes: readonly HeldWrite[]): ConvexStore =>
  new ConvexStore(ctx, new Map(writes.map((write) => [ref(write), write.rowId])));

/** docs/spec/principles.yaml, Cost */
export const hostedHeads = async (store: Store, writes: readonly HeldWrite[]): Promise<void> => {
  await Promise.all(writes.map(async (write) => await store.head(ref(write))));
};

/** {@link Hold}; {@link HostedLaw} */
export const hostedFields = async (
  store: Store,
  writes: readonly HeldWrite[],
): Promise<HostedField[]> => {
  if (writes.length === 0) return [];
  const out: HostedField[] = [];
  const folders: Folder[] = [];
  const fields = writes.map((write) => ({ ...write, ref: ref(write) }));
  for (const { ref, table, rowId, field: name, kind: declared, rest, before, written } of fields) {
    const kind = ensureKind(declared);
    const { value, entry } = before;
    const read = await store.head(ref);
    const hosted = await new Host(store).write(
      {
        field: ref,
        table,
        rowId,
        name,
        kind,
        value,
        ...(entry === undefined ? {} : { entry }),
        written: written.kind === "value" ? written.value : (emptyValue(kind) ?? null),
      },
      read,
    );
    if (typeof hosted === "string") {
      out.push(hosted);
      continue;
    }
    const folding = new Folder(store);
    folders.push(folding);
    const folded = await folding.fold(
      {
        field: ref,
        table,
        rowId,
        name,
        kind,
        value,
        stands: written.kind === "value" ? written.value : (emptyValue(kind) ?? null),
        rest,
        ...(entry === undefined ? {} : { entry }),
        own: [hosted],
      },
      read,
    );
    const index = folding.named(hosted.writer);
    if (index === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a hosted run's row its field's fold did not take");
    out.push({
      folded,
      row: { writer: hosted.writer, index, records: hosted.records },
    });
  }
  await Folder.close(folders);
  return out;
};
