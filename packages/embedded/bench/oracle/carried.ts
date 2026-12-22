/**
 * The oracle's stand-in for the push endpoint's part of a held call before each record became a
 * step: a run's held fields carried to one `fields:push` of `Heads` alone
 * (`component/chunked/heads.ts`), each row a record names read before its handler runs, each
 * field born in the call, each record's held entries with what its handler declared and left,
 * and the folds the push answers written into their rows (docs/spec/fields/log.yaml, Snapshot,
 * Hold; docs/spec/fields/merge.yaml, Versioned). The `carry` and `system` harnesses drive `Push`
 * through it where the product drives it through `Cross`'s steps.
 */
import type { GenericDataModel, GenericDocument, GenericMutationCtx } from "convex/server";
import { type Infer, v, type Value } from "convex/values";

import {
  headsAnswerValidator,
  heldLeftValidator,
  type Left,
  type Place,
  placeValidator,
} from "../../src/component/chunked/heads";
import { Unpushed } from "../../src/component/chunked/unpushed";
import { digest } from "../../src/component/chunked/version";
import { heldAnswerValidator } from "../../src/component/sequenced/answers";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { DocumentSize } from "../../src/lib/size";
import { decodeValue } from "../../src/runtime/context/values";
import { Embedded } from "../../src/schema/embedded";
import { emptyValue } from "../../src/sequence/schema";
import { equalValues } from "../../src/sequence/values";
import { type Owed, Recorder } from "../../src/server/recorder";
import { Folds } from "../../src/server/folds";
import { HeldKind } from "../../src/server/held";
import { Paged, pagedValidator } from "../../src/server/paged";
import { entryOf, Settles, valueOf } from "../../src/server/settles";
import type { Usage } from "../../src/lib/limit";
import type { Deployment } from "./deployment";

const rowValidator = () => v.object({ table: v.string(), rowId: v.string() });

/** What a run carried to its one `fields:push` before each record became a step. */
export const headsValidator = () =>
  v.object({
    writer: v.string(),
    forget: v.array(v.string()),
    whole: v.boolean(),
    identity: v.optional(v.string()),
    places: pagedValidator(placeValidator()),
    born: pagedValidator(rowValidator()),
    spelled: pagedValidator(v.object({ id: v.string(), lineage: v.string() })),
    /** The call's one record (docs/spec/sync/push.yaml, Batch), absent where it carries none. */
    record: v.optional(
      v.object({
        counter: v.number(),
        argued: v.optional(v.literal(true)),
        /** The digest of the record's declared argument, which the product's step hands the run as
         * the fold's render instead (`component/crossing.ts`, `argued`). */
        declared: v.optional(v.string()),
        wrote: pagedValidator(rowValidator()),
        held: pagedValidator(heldLeftValidator()),
      }),
    ),
  });
export type HeadsArgs = Infer<ReturnType<typeof headsValidator>>;

export const headsAnsweredValidator = () =>
  v.object({
    record: v.optional(
      v.object({ counter: v.number(), held: pagedValidator(heldAnswerValidator()) }),
    ),
    ...headsAnswerValidator().fields,
  });
export type HeadsAnswer = Infer<ReturnType<typeof headsAnsweredValidator>>;

type Ctx = Pick<GenericMutationCtx<GenericDataModel>, "db" | "scheduler">;
type Sent = NonNullable<HeadsArgs["record"]>;
type Pushed = Omit<Sent, "wrote" | "held"> & {
  readonly wrote: readonly { table: string; rowId: string }[];
  readonly held: readonly Sent["held"][number][number][];
};
type Row = { table: string; rowId: string };

export class Carried {
  readonly #rows = new Map<string, GenericDocument | null>();
  /** docs/spec/fields/log.yaml, Removed */
  readonly #places = new Map<string, { place: Omit<Place, "row">; left: Left["kind"] }>();
  readonly #born = new Map<string, Row>();
  readonly #gone = new Set<string>();
  readonly #spelled = new Map<string, string>();
  #record: Sent | undefined;
  readonly #left = new Map<string, { table: string; rowId: string; name: string; value: Value }>();
  readonly #forget: string[];
  readonly #owed = new Map<string, Owed>();

  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Deployment["installation"],
    private readonly call: { writer: string; forget: readonly string[]; whole: boolean },
    private readonly identity: string | undefined,
    born: readonly Row[] = [],
  ) {
    for (const row of born) this.#born.set(Carried.#key(row), row);
    this.#forget = [...call.forget];
  }

  get carried(): boolean {
    return this.#record !== undefined || this.#forget.length > 0;
  }

  /** docs/spec/fields/log.yaml, Snapshot, Born */
  async read(
    rows: readonly Row[],
    bases: {
      stale: (table: string, rowId: string) => boolean;
      stood: (table: string, rowId: string) => Promise<GenericDocument | null | undefined>;
    },
  ): Promise<void> {
    for (const row of rows) {
      const key = Carried.#key(row);
      const read = this.#rows.get(key);
      if (read !== undefined && (read !== null || !this.#born.has(key))) continue;
      const id = this.ctx.db.normalizeId(row.table, row.rowId);
      const stood = bases.stale(row.table, row.rowId)
        ? await bases.stood(row.table, row.rowId)
        : id === null
          ? null
          : await this.ctx.db.get(row.table, id);
      if (stood === undefined) throw Unpushed.encode({ kind: "unsnapshot" });
      this.#rows.set(key, stood);
    }
  }

  bear(rows: readonly Row[]): void {
    for (const row of rows) this.#born.set(Carried.#key(row), row);
  }

  born(row: Row): boolean {
    return this.#born.has(Carried.#key(row));
  }

  leave(place: { table: string; rowId: string; name: string }, value: Value): void {
    this.#left.set(`${Carried.#key(place)}\u0000${place.name}`, { ...place, value });
  }

  get left(): readonly { table: string; rowId: string; name: string; value: Value }[] {
    return [...this.#left.values()];
  }

  drop(rows: readonly Row[]): void {
    for (const row of rows) this.#gone.add(Carried.#key(row));
  }

  spell(pairs: Iterable<readonly [string, string]>): void {
    for (const [id, lineage] of pairs) this.#spelled.set(id, lineage);
  }

  add(pushed: Pushed): void {
    for (const { field, table, rowId, name, left } of pushed.held) {
      const kind = this.installation.kinds.get(table)?.get(name);
      if (HeldKind.decode(kind) === undefined) continue;
      const place = this.#places.get(field)?.place ?? { field, table, rowId, name, kind };
      this.#places.set(field, { place, left: left.kind });
    }
    if (this.#record !== undefined)
      throw new EmbeddedInvariantError("oracle: a call carries one record");
    this.#record = {
      ...pushed,
      wrote: Paged.encode(pushed.wrote),
      held: Paged.encode(pushed.held),
    };
  }

  take(): HeadsArgs {
    const places = [...this.#places.values()];
    const framed = this.#framed(places.map(({ place }) => place));
    const record = this.#record;
    this.#record = undefined;
    return {
      writer: this.call.writer,
      forget: this.#forget.splice(0),
      whole: this.call.whole,
      ...(this.identity === undefined ? {} : { identity: this.identity }),
      places: Paged.encode(
        places.map(({ place, left }) => ({ ...place, row: this.#row(place, left, framed) })),
      ),
      born: Paged.encode([...this.#born.values()]),
      spelled: Paged.encode([...this.#spelled].map(([id, lineage]) => ({ id, lineage }))),
      ...(record === undefined ? {} : { record }),
    };
  }

  /** docs/spec/mutations/nested.yaml, Seated */
  owe(owed: readonly Owed[]): void {
    for (const patch of owed)
      this.#owed.set(Carried.#key({ table: patch.table, rowId: patch.id }), patch);
  }

  get unwritten(): Partial<Usage> {
    return Recorder.unwritten(this.#owed.values());
  }

  async flush(): Promise<void> {
    const owed = [...this.#owed.values()];
    this.#owed.clear();
    for (const { table, id, plain } of owed) await this.ctx.db.patch(table, id, plain);
  }

  /** docs/spec/fields/merge.yaml, Versioned; docs/spec/fields/log.yaml, Removed */
  async enter(answer: Pick<HeadsAnswer, "entered" | "woken">): Promise<void> {
    const patches = new Map<
      string,
      {
        table: string;
        rowId: string;
        patch: Record<string, Value>;
        versions: Record<string, Value>;
      }
    >();
    const removed = new Set(
      [...this.#places.values()].flatMap(({ place, left }) =>
        left === "removed" ? [`${Carried.#key(place)}\u0000${place.name}`] : [],
      ),
    );
    this.#places.clear();
    for (const { table, rowId, name, value, version, present, kind } of Paged.decode(
      answer.entered,
    )) {
      const key = Carried.#key({ table, rowId });
      const held = patches.get(key) ?? { table, rowId, patch: {}, versions: {} };
      patches.set(key, held);
      held.versions[name] = version;
      const shown = present || this.#left.has(`${key}\u0000${name}`);
      if (value !== undefined && (shown || !equalValues(value, emptyValue(kind) ?? null)))
        held.patch[name] = value;
      else if (value === undefined && removed.has(`${key}\u0000${name}`)) {
        const before = this.#rows.get(key);
        if (!this.#born.has(key) && before !== undefined && before !== null)
          held.patch[name] = before[name];
      }
    }
    for (const [at, { table, rowId, name }] of this.#left) {
      const key = Carried.#key({ table, rowId });
      const before = this.#rows.get(key);
      if (this.#born.has(key) || before === undefined || before === null) continue;
      const held = patches.get(key) ?? { table, rowId, patch: {}, versions: {} };
      patches.set(key, held);
      if (!Object.hasOwn(held.patch, name)) held.patch[name] = before[name];
      this.#left.delete(at);
    }
    for (const [key, { table, rowId, patch, versions }] of patches) {
      if (this.#gone.has(key)) continue;
      const id = this.ctx.db.normalizeId(table, rowId);
      const read = this.#rows.get(key);
      const row =
        id === null
          ? null
          : read === undefined || read === null
            ? await this.ctx.db.get(table, id)
            : read;
      if (id === null || row === null) continue;
      const owed = this.#owed.get(key);
      this.#owed.delete(key);
      const embedded =
        Object.keys(versions).length === 0
          ? undefined
          : decodeValue(
              Embedded.decode(row).with({ ...Embedded.decode(row).versions, ...versions }).value,
            );
      await this.ctx.db.patch(table, id, {
        ...owed?.plain,
        ...patch,
        ...(embedded === undefined ? {} : { embedded }),
      });
    }
    await this.flush();
    await new Settles(this.ctx.scheduler).rows(Paged.decode(answer.woken));
  }

  #row(
    { table, rowId, name, kind }: Omit<Place, "row">,
    left: Left["kind"],
    framed: ReadonlyMap<string, { base: number; stored: number }>,
  ): Place["row"] {
    const key = Carried.#key({ table, rowId });
    const row = this.#born.has(key) ? null : (this.#rows.get(key) ?? null);
    const held = HeldKind.decode(kind);
    const value =
      held === undefined ? null : valueOf(row ?? this.#rows.get(key) ?? null, name, held);
    const entry = entryOf(row, name);
    const entries = Embedded.decode(row).shown;
    const at = framed.get(`${key}\u0000${name}`) ?? { base: 0, stored: 0 };
    const stood = row?.[name] !== undefined;
    const room = row === null ? undefined : this.installation.room(table, rowId, row);
    return {
      value,
      digest: digest(value),
      ...(entry === undefined ? {} : { entry }),
      ...(entries === undefined ? {} : { entries }),
      bytes: row === null ? 0 : DocumentSize.value(row),
      rest: Folds.rest(row, name),
      present: left === "removed" ? false : left === "wrote" || stood,
      ...(typeof room === "string" ? { room } : {}),
      ...(row === null ? { gone: true as const } : {}),
      framed: {
        row: key,
        base: at.base,
        stored: at.stored,
        ...(stood ? {} : { absent: true as const }),
      },
    };
  }

  /** docs/spec/fields/log.yaml, Hold */
  #framed(places: readonly Omit<Place, "row">[]): Map<string, { base: number; stored: number }> {
    const names = new Map<string, Set<string>>();
    for (const { table, rowId, name } of places) {
      const key = Carried.#key({ table, rowId });
      names.set(key, (names.get(key) ?? new Set()).add(name));
    }
    const out = new Map<string, { base: number; stored: number }>();
    for (const [key, held] of names) {
      const row = this.#born.has(key) ? null : (this.#rows.get(key) ?? null);
      if (row === null) continue;
      const framed: Record<string, unknown> = { ...row };
      const embedded = Embedded.decode(row);
      const entries: Record<string, unknown> = { ...embedded.versions };
      const stored = new Map<string, number>();
      for (const name of held) {
        const value: unknown = row[name];
        stored.set(name, value === undefined ? 0 : Carried.#size(name) + DocumentSize.value(value));
        delete framed[name];
        delete entries[name];
      }
      const kept = embedded.with(entries).value;
      const base = DocumentSize.value({
        ...framed,
        ...(kept === undefined ? {} : { embedded: kept }),
      });
      for (const [name, bytes] of stored) out.set(`${key}\u0000${name}`, { base, stored: bytes });
    }
    return out;
  }

  static #size(this: void, name: string): number {
    const size = new DocumentSize();
    size.key(name);
    return size.bytes;
  }

  static #key(this: void, { table, rowId }: Row): string {
    return `${table}\u0000${rowId}`;
  }
}
