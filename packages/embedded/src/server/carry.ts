import type { GenericDataModel, GenericDocument, GenericMutationCtx } from "convex/server";
import type { Value } from "convex/values";

import type { HeadsAnswer, HeadsArgs } from "../component/chunked/heads";
import { digest } from "../component/chunked/version";
import { record as recordOf } from "../lib/record";
import { decodeValue } from "../runtime/context/values";
import { DocumentSize } from "../lib/size";
import { Schema } from "../sequence/schema";
import { Values } from "../sequence/values";
import { HeldKind } from "./held";
import type { Bases } from "./bases";
import type { Installation } from "./installation";
import { Unpushed } from "../component/chunked/unpushed";
import { Folds } from "./folds";
import { Paged } from "./paged";
import { entryOf, Settles, valueOf } from "./settles";
import type { Born, Hold, Removed, Snapshot, Woken } from "../../../../docs/spec/fields/log.yaml";
import type { Versioned } from "../../../../docs/spec/fields/merge.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;
type Place = HeadsArgs["places"][number][number];
type Sent = HeadsArgs["records"][number];
/** What a record's handler left of a held field ({@link Removed}). */
type Left = Sent["held"][number][number]["left"]["kind"];
/** A record's held entries as its run leaves them, before `fields.push` takes them paged. */
type Pushed = Omit<Sent, "wrote" | "held"> & {
  readonly wrote: readonly { table: string; rowId: string }[];
  readonly held: readonly Sent["held"][number][number][];
};

/**
 * {@link Snapshot}, {@link Hold}: a run's held fields as it carries them to its one `fields.push`:
 * each row a record names read before the record's handler runs, each field born in the call, and
 * each record's held entries with what its handler declared and left; then each fold the push
 * answers written into its row ({@link Versioned}) and each settle it leaves woken ({@link Woken}).
 */
export class Carry {
  /** Each row read before a record of the run wrote it, by `table\u0000rowId`. */
  readonly #rows = new Map<string, GenericDocument | null>();
  /** Each held field the run's records name, with what the last of them left of it. */
  readonly #places = new Map<string, { place: Omit<Place, "row">; left: Left }>();
  readonly #born = new Map<string, { table: string; rowId: string }>();
  /** Rows a record of the run deleted, which hold no fold. */
  readonly #gone = new Set<string>();
  readonly #spelled = new Map<string, string>();
  readonly #records: Sent[] = [];
  /** What each record of the run left of a held field, by `table\u0000rowId\u0000name`, which a
   * later record of the run reads as Convex's run reads its own write. */
  readonly #left = new Map<string, { table: string; rowId: string; name: string; value: Value }>();
  /** The markers its device's fence made durable, until the run's push takes them. */
  readonly #forget: string[];

  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    private readonly call: { writer: string; forget: readonly string[]; whole: boolean },
    private readonly identity: string | undefined,
    born: readonly { table: string; rowId: string }[] = [],
  ) {
    for (const row of born) this.#born.set(Carry.#key(row), row);
    this.#forget = [...call.forget];
  }

  /** Whether the run carries any held record, or markers its device's fence made durable. */
  get carried(): boolean {
    return this.#records.length > 0 || this.#forget.length > 0;
  }

  /** {@link Snapshot}, {@link Born}: `rows` as `bases` reads them before the record naming them
   * runs, each once a run: on the stale snapshot, which ends the call where it is not the
   * transaction's own, unless the call wrote the row, a row a record of the call inserted once it
   * holds what the insert stored. */
  async read(
    rows: readonly { table: string; rowId: string }[],
    bases: Pick<Bases, "stood" | "stale">,
  ): Promise<void> {
    for (const row of rows) {
      const key = Carry.#key(row);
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

  /** {@link Hold}: rows a record of the call inserted, which hold nothing before it. */
  bear(rows: readonly { table: string; rowId: string }[]): void {
    for (const row of rows) this.#born.set(Carry.#key(row), row);
  }

  /** {@link Hold}: whether a record of the call inserted `row`, whose fields hold the run's write
   * bare. */
  born(row: { table: string; rowId: string }): boolean {
    return this.#born.has(Carry.#key(row));
  }

  /** What a record's handler left of `place`, which the run's later records read. */
  leave(place: { table: string; rowId: string; name: string }, value: Value): void {
    this.#left.set(`${Carry.#key(place)}\u0000${place.name}`, { ...place, value });
  }

  /** What the run's records left of their held fields, in the order they left it. */
  get left(): readonly { table: string; rowId: string; name: string; value: Value }[] {
    return [...this.#left.values()];
  }

  /** Rows a record of the run deleted. */
  drop(rows: readonly { table: string; rowId: string }[]): void {
    for (const row of rows) this.#gone.add(Carry.#key(row));
  }

  /** Hosted ids the run found spelled as their devices minted them. */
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
    this.#records.push({
      ...pushed,
      wrote: Paged.encode(pushed.wrote),
      held: Paged.encode(pushed.held),
    });
  }

  /** What `fields.push` takes of the run, its records then taken. */
  take(after: { bytesWritten: number; documentsWritten: number }): HeadsArgs {
    const places = [...this.#places.values()];
    const framed = this.#framed(places.map(({ place }) => place));
    const args: HeadsArgs = {
      writer: this.call.writer,
      forget: this.#forget.splice(0),
      whole: this.call.whole,
      ...(this.identity === undefined ? {} : { identity: this.identity }),
      places: Paged.encode(
        places.map(({ place, left }) => ({ ...place, row: this.#row(place, left, framed) })),
      ),
      born: Paged.encode([...this.#born.values()]),
      spelled: Paged.encode([...this.#spelled].map(([id, lineage]) => ({ id, lineage }))),
      after,
      records: this.#records.splice(0),
    };
    return args;
  }

  /** {@link Versioned}: each fold the push answered written into its row, its value where shown,
   * every other held field the run left back as its row held it before the run, a field the run
   * removed whose fold answered that row's value back to it ({@link Removed}), and each settle
   * it leaves woken: a row read before the run holds the version entries it read, for no handler
   * writes them and the patch reads the row in its transaction, so only a row the call inserted is
   * read again. */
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
        left === "removed" ? [`${Carry.#key(place)}\u0000${place.name}`] : [],
      ),
    );
    this.#places.clear();
    for (const { table, rowId, name, value, version, present, kind } of Paged.decode(
      answer.entered,
    )) {
      const key = Carry.#key({ table, rowId });
      const held = patches.get(key) ?? { table, rowId, patch: {}, versions: {} };
      patches.set(key, held);
      held.versions[name] = version;
      const shown = present || this.#left.has(`${key}\u0000${name}`);
      if (value !== undefined && (shown || !Values.equal(value, Schema.empty(kind) ?? null)))
        held.patch[name] = value;
      else if (value === undefined && removed.has(`${key}\u0000${name}`)) {
        const before = this.#rows.get(key);
        if (!this.#born.has(key) && before !== undefined && before !== null)
          held.patch[name] = before[name];
      }
    }
    for (const [at, { table, rowId, name }] of this.#left) {
      const key = Carry.#key({ table, rowId });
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
      const embedded =
        Object.keys(versions).length === 0
          ? undefined
          : decodeValue({ ...recordOf(row.embedded), ...versions });
      await this.ctx.db.patch(table, id, {
        ...patch,
        ...(embedded === undefined ? {} : { embedded }),
      });
    }
    await new Settles(this.ctx.scheduler).rows(Paged.decode(answer.woken));
  }

  /** `present`: whether the row as the run's handler left it holds the field's key, so the empty
   * fold of a field it removed is not written back ({@link Removed}); the value, its digest and
   * `framed` are the row before the push. */
  #row(
    { table, rowId, name, kind }: Omit<Place, "row">,
    left: Left,
    framed: ReadonlyMap<string, { base: number; stored: number }>,
  ): Place["row"] {
    const key = Carry.#key({ table, rowId });
    const row = this.#born.has(key) ? null : (this.#rows.get(key) ?? null);
    const held = HeldKind.decode(kind);
    const value =
      held === undefined ? null : valueOf(row ?? this.#rows.get(key) ?? null, name, held);
    const entry = entryOf(row, name);
    const at = framed.get(`${key}\u0000${name}`) ?? { base: 0, stored: 0 };
    const stood = row?.[name] !== undefined;
    const room = row === null ? undefined : this.installation.room(table, rowId, row);
    return {
      value,
      digest: digest(value),
      ...(entry === undefined ? {} : { entry }),
      ...(row?.embedded === undefined ? {} : { entries: row.embedded }),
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

  /** {@link Hold}: how each place's row stands before the push patches it, at its size as Convex
   * measures it, every held field of the row the push holds and its version entry left out. */
  #framed(places: readonly Omit<Place, "row">[]): Map<string, { base: number; stored: number }> {
    const names = new Map<string, Set<string>>();
    for (const { table, rowId, name } of places) {
      const key = Carry.#key({ table, rowId });
      names.set(key, (names.get(key) ?? new Set()).add(name));
    }
    const out = new Map<string, { base: number; stored: number }>();
    for (const [key, held] of names) {
      const row = this.#born.has(key) ? null : (this.#rows.get(key) ?? null);
      if (row === null) continue;
      const framed: Record<string, unknown> = { ...row };
      const entries: Record<string, unknown> = { ...recordOf(row.embedded) };
      const stored = new Map<string, number>();
      for (const name of held) {
        const value: unknown = row[name];
        stored.set(name, value === undefined ? 0 : Carry.#size(name) + DocumentSize.value(value));
        delete framed[name];
        delete entries[name];
      }
      const base = DocumentSize.value({ ...framed, embedded: entries });
      for (const [name, bytes] of stored) out.set(`${key}\u0000${name}`, { base, stored: bytes });
    }
    return out;
  }

  static #size(this: void, name: string): number {
    const size = new DocumentSize();
    size.key(name);
    return size.bytes;
  }

  static #key(this: void, { table, rowId }: { table: string; rowId: string }): string {
    return `${table}\u0000${rowId}`;
  }
}
