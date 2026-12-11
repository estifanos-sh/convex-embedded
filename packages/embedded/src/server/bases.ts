import type {
  FunctionArgs,
  FunctionReturnType,
  GenericDataModel,
  GenericDocument,
  GenericMutationCtx,
} from "convex/server";
import { type Value } from "convex/values";

import { Meter, type Read } from "../component/meter";
import { Domain } from "../lib/domain";
import { EmbeddedError, hostedError, inadmissible } from "../lib/error";
import { hashValue } from "../lib/hash";
import { DocumentSize } from "../lib/size";
import { Bytes } from "../component/sequenced/bytes";
import { type Cut, Cuts } from "../component/sequenced/cut";
import { Handed } from "../component/sequenced/handed";
import type { Tailed } from "../component/sequenced/tail";
import { Lineage, type Named, type Positions } from "../component/sequenced/lineage";
import { Log } from "../component/sequenced/log";
import { Same } from "../component/sequenced/same";
import { fieldValue } from "../schema/field";
import { Row } from "../sequence/fold/row";
import { HeldKind } from "./held";
import type { Installation } from "./installation";
import type { Viewed } from "../component/viewed";
import { Settles } from "./settles";
import { Transport } from "./transport";
import { Unminted } from "./unminted";
import type {
  Adopted,
  Delta,
  Faithful,
  Fence,
  Rendered,
  Reads,
  Snapshot,
  Stated,
  Tail as TailLaw,
  Unlanded,
  Unplaced,
  Walk,
} from "../../../../docs/spec/fields/log.yaml";
import type { Seated } from "../../../../docs/spec/mutations/nested.yaml";
import type { Calls, Owned, Runs } from "../../../../docs/spec/mutations/replay.yaml";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";

type Ctx = Pick<GenericMutationCtx<GenericDataModel>, "db" | "meta" | "runQuery" | "runMutation">;

type Viewer = Installation["component"]["fields"]["view"];
export type Seen = FunctionReturnType<Viewer>["fields"][number] & { readonly unseeded?: true };
type Ask = FunctionArgs<Viewer>["fields"][number];

/** {@link Walk}: a walked view, and the render the walk answered a later record of its field as
 * if the records before it rendered, which its run takes once one of them rendered it ({@link
 * Runs}). */
export type Walked = Seen & { readonly again?: Cut[] };

/** {@link Runs} */
export interface Prepared {
  readonly rows: readonly { table: string; rowId: string; row: GenericDocument | null }[];
  /** None where the call walked no view for the record, which then views itself. */
  readonly seen?: readonly { field: string; view: Walked }[];
  readonly behind: boolean;
  /** {@link Walk} */
  readonly from?: readonly { field: string; value?: Value | undefined }[];
}

export interface RecordField {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly ref: string;
  readonly row: ArrayBuffer;
  readonly ranged: boolean;
  readonly tail?: Tailed | undefined;
  /** {@link Unlanded}: the digest of the value the device seeded the field from at its insert,
   * which the field's first state must be the seed of for the row to fold. */
  readonly seed?: string | undefined;
}

/** {@link Reads}: a collaborative field of a row the record names that the record does not name,
 * which its run reads at the head as it reads the ones it names; never one held as chunks, which
 * reads as Prepared states. */
export interface Beside {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly ref: string;
}

/** A field a view is asked of: one the record names, by its row, or one beside them. */
type Asked = Pick<RecordField, "table" | "rowId" | "field" | "ref" | "ranged" | "seed"> & {
  readonly row?: ArrayBuffer | undefined;
};

export interface Compiled {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly ref: string;
  readonly kind: unknown;
  readonly step: { readonly digest: string; readonly row?: ArrayBuffer | undefined };
}

export interface Based {
  readonly started: boolean;
  readonly value: Value | undefined;
  /** In lineage ids, hosted only at the verdict: the run's own inserts are named once it ran. */
  readonly through: Value | undefined;
  readonly below?: boolean;
}

const key = (table: string, rowId: string): string => `${table}\u0000${rowId}`;

/** {@link Reads}, {@link Snapshot} */
export class Bases {
  readonly #fields = new Map<string, RecordField[]>();
  readonly #beside = new Map<string, Beside[]>();
  readonly #based = new Map<string, Promise<Based>>();
  /** {@link Patch} */
  readonly #framed = new Map<string, Value | undefined>();
  readonly #written: ReadonlySet<string>;
  /** The rows the record's held fields name, which no view reads and the snapshot answers. */
  readonly #held: ReadonlyMap<string, { table: string; rowId: string }>;
  readonly #adopted: Compiled[] = [];
  readonly #tails: Map<string, Handed>;
  readonly #fresh = new Map<string, Handed>();
  readonly #viewed = new Map<string, Viewed>();
  readonly #rendered = new Map<string, Cut[]>();
  readonly #walked = new Map<string, { rendered: Cut[]; tail: Tailed }>();
  readonly #digests = new Map<string, { value: Value | undefined; digest: string }>();
  /** {@link Unlanded}: the fields whose first state is not the seed their row was keyed on. */
  readonly #unseeded = new Set<string>();
  #asked: Promise<void> | undefined;
  #snapped: Promise<ReadonlyMap<string, GenericDocument | null>> | undefined;
  #entered = false;
  #behind: boolean;
  #seated = false;
  #unmetered = Meter.UNREAD;

  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    fields: readonly RecordField[],
    held: readonly { table: string; rowId: string }[],
    written: ReadonlySet<string>,
    private readonly hosting: (table: string, field: string, value: Value) => Promise<Value>,
    private readonly placed: (
      table: string,
      field: string,
      value: Value,
    ) => { value: Value; ids: Positions[] },
    private readonly named: (pairs: readonly Named[]) => void,
    private readonly row: (table: string, rowId: string) => Promise<GenericDocument | null>,
    tails: readonly { field: string; tail: Tailed }[],
    private readonly inserting: string[],
    private readonly prepared?: Prepared,
    private readonly log?: () => Promise<ReadonlyMap<string, Handed>>,
  ) {
    this.#behind = prepared?.behind === true;
    this.#tails = new Map(tails.map(({ field, tail }) => [field, new Handed(tail)]));
    for (const held of fields) {
      const at = key(held.table, held.rowId);
      this.#fields.set(at, [...(this.#fields.get(at) ?? []), held]);
    }
    for (const beside of Bases.beside(installation, fields)) {
      const at = key(beside.table, beside.rowId);
      this.#beside.set(at, [...(this.#beside.get(at) ?? []), beside]);
    }
    this.#written = written;
    this.#held = new Map(held.map(({ table, rowId }) => [key(table, rowId), { table, rowId }]));
  }

  /** A pushed row the codec refuses is the record's invalid argument, never the deployment's fault. */
  static #decode(this: void, row: ArrayBuffer): Row {
    try {
      return Row.decode(new Uint8Array(row));
    } catch (error) {
      if (error instanceof EmbeddedError)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `a pushed field row: ${error.message}`);
      throw error;
    }
  }

  static named(
    this: void,
    fields: readonly {
      table: string;
      rowId: string;
      field: string;
      row: ArrayBuffer;
      seed?: string | undefined;
    }[],
  ): RecordField[] {
    return fields.map(({ table, rowId, field, row, seed }) => {
      const ref = Lineage.ref(table, rowId, field);
      const decoded = Bases.#decode(row);
      return {
        table,
        rowId,
        field,
        ref,
        row,
        ranged: Log.ranged(decoded),
        ...(seed === undefined ? {} : { seed }),
      };
    });
  }

  /** {@link Reads}: each collaborative field, not held as chunks, of each row `fields` name that
   * they do not name, in the order the rows are first named and the schema declares the fields. */
  static beside(
    this: void,
    installation: Pick<Installation, "kinds">,
    fields: readonly { table: string; rowId: string; field: string }[],
  ): Beside[] {
    const out: Beside[] = [];
    const rows = new Set<string>();
    const named = new Set(
      fields.map(({ table, rowId, field }) => Lineage.ref(table, rowId, field)),
    );
    for (const { table, rowId } of fields) {
      const at = key(table, rowId);
      if (rows.has(at)) continue;
      rows.add(at);
      for (const [field, kind] of installation.kinds.get(table) ?? []) {
        const ref = Lineage.ref(table, rowId, field);
        if (HeldKind.decode(kind) === undefined && !named.has(ref))
          out.push({ table, rowId, field, ref });
      }
    }
    return out;
  }

  /** {@link Adopted} */
  get adopted(): readonly Compiled[] {
    return this.#adopted;
  }

  /** {@link TailLaw}: each by the ref `names` spells its row. */
  tails(names: (table: string, rowId: string) => string): { field: string; tail: Tailed }[] {
    return [...this.#tails].map(([ref, tail]) => ({
      field: this.#spelled(ref, names),
      tail: tail.wire,
    }));
  }

  /** {@link Delta}: what the views and adopts of this run added to the tails it was handed. */
  fresh(names: (table: string, rowId: string) => string): Map<string, Handed> {
    return new Map([...this.#fresh].map(([ref, held]) => [this.#spelled(ref, names), held]));
  }

  #spelled(ref: string, names: (table: string, rowId: string) => string): string {
    const named = this.fields.find((field) => field.ref === ref);
    return named === undefined
      ? ref
      : Lineage.ref(named.table, names(named.table, named.rowId), named.field);
  }

  /**
   * {@link Seated}: views every field the record names of a row that stands, answering the value
   * each view moves its row's to, which the run seats at its first nested call; from then on the
   * rows hold them and no read applies a view.
   */
  async seat(
    read: (table: string, rowId: string) => Promise<GenericDocument | null>,
  ): Promise<{ table: string; rowId: string; field: string; value: Value | undefined }[]> {
    if (this.#seated) return [];
    const out: { table: string; rowId: string; field: string; value: Value | undefined }[] = [];
    for (const { table, rowId, field } of [...this.fields, ...this.#besides]) {
      const row = await read(table, rowId);
      if (row === null) continue;
      const { value } = await this.based(table, rowId, field, row);
      const held = Bases.#value(row, field);
      const ref = Lineage.ref(table, rowId, field);
      if (hashValue(Domain.PLAIN, value ?? null) !== this.digest(ref, held))
        out.push({ table, rowId, field, value });
    }
    this.#seated = true;
    return out;
  }

  /** `value`'s digest, hashed once while `ref`'s row holds that same value ({@link Owned}). */
  digest(ref: string, value: Value | undefined): string {
    const held = this.#digests.get(ref);
    if (held !== undefined && held.value === value) return held.digest;
    const digest = hashValue(Domain.PLAIN, value ?? null);
    this.#digests.set(ref, { value, digest });
    return digest;
  }

  #take(ref: string, delta: Tailed): Tailed {
    this.#fresh.set(ref, (this.#fresh.get(ref) ?? new Handed()).merge(delta));
    const held = (this.#tails.get(ref) ?? new Handed()).merge(delta);
    this.#tails.set(ref, held);
    return held.wire;
  }

  get fields(): readonly RecordField[] {
    return [...this.#fields.values()].flat();
  }

  get #besides(): readonly Beside[] {
    return [...this.#beside.values()].flat();
  }

  get rows(): readonly { table: string; rowId: string }[] {
    return [...this.#fields.values()].flatMap((held) =>
      held[0] === undefined ? [] : [{ table: held[0].table, rowId: held[0].rowId }],
    );
  }

  /** {@link Snapshot} */
  enter(): void {
    this.#entered = true;
  }

  /** {@link Snapshot} */
  stale(table: string, rowId: string): boolean {
    return !this.#entered && !this.#written.has(key(table, rowId));
  }

  names(table: string, rowId: string): boolean {
    return this.#fields.has(key(table, rowId));
  }

  /** {@link Snapshot}, {@link Fence}: a row the record names, of a field it logs or holds. */
  snapshots(table: string, rowId: string): boolean {
    const at = key(table, rowId);
    return this.#fields.has(at) || this.#held.has(at);
  }

  /** {@link Snapshot}, {@link Fence} */
  async read(
    table: string,
    rowId: string,
  ): Promise<{ row: GenericDocument | null; stale: boolean }> {
    if (this.stale(table, rowId)) {
      const row = (await (this.#snapped ??= this.#snap())).get(key(table, rowId));
      if (row !== undefined && row !== null) {
        this.#unmetered = Meter.more(this.#unmetered, {
          databaseQueries: 1,
          documentsRead: 1,
          bytesRead: DocumentSize.value(row),
        });
        return { row, stale: true };
      }
    }
    const id = this.ctx.db.normalizeId(table, rowId);
    return { row: id === null ? null : await this.ctx.db.get(table, id), stale: false };
  }

  /** {@link Snapshot}: a row the record names and has not written as the stale snapshot holds it,
   * none where that snapshot is not the transaction's own. */
  async stood(table: string, rowId: string): Promise<GenericDocument | null | undefined> {
    return (await (this.#snapped ??= this.#snap())).get(key(table, rowId));
  }

  /** {@link Snapshot}, {@link Room}: every row the record names and has not written, in one read. */
  async #snap(): Promise<ReadonlyMap<string, GenericDocument | null>> {
    if (this.prepared?.seen !== undefined)
      return new Map(this.prepared.rows.map(({ table, rowId, row }) => [key(table, rowId), row]));
    const rows = [
      ...this.rows,
      ...[...this.#held].flatMap(([at, row]) => (this.#fields.has(at) ? [] : [row])),
    ].filter(({ table, rowId }) => this.stale(table, rowId));
    const { rows: read, at } = await Settles.read(
      this.ctx,
      rows.map(({ table, rowId }) => ({ table, id: rowId })),
    );
    if (at !== this.ctx.meta.getSnapshotTs()) return new Map();
    return new Map(rows.map(({ table, rowId }, at) => [key(table, rowId), read[at] ?? null]));
  }

  /** {@link Snapshot} */
  get unmetered(): Read {
    return this.#unmetered;
  }

  /** {@link Removed} */
  async overlay(table: string, row: GenericDocument): Promise<Record<string, Value | undefined>> {
    const rowId = typeof row._id === "string" ? row._id : "";
    const out: Record<string, Value | undefined> = {};
    if (this.#seated) return out;
    const at = key(table, rowId);
    for (const { field } of [...(this.#fields.get(at) ?? []), ...(this.#beside.get(at) ?? [])])
      out[field] = (await this.based(table, rowId, field, row)).value;
    return out;
  }

  async based(table: string, rowId: string, field: string, row: GenericDocument): Promise<Based> {
    const ref = Lineage.ref(table, rowId, field);
    if (this.#viewing(table, rowId, field) !== undefined) await (this.#asked ??= this.#ask());
    const held = this.#based.get(ref);
    if (held !== undefined) return await held;
    const value = Bases.#value(row, field);
    const based = this.#base(table, rowId, field, value);
    this.#based.set(ref, based);
    return await based;
  }

  #named(table: string, rowId: string, field: string): RecordField | undefined {
    return this.#fields.get(key(table, rowId))?.find((entry) => entry.field === field);
  }

  /** {@link Reads}: a field the run reads at the head, named or beside one named. */
  #viewing(table: string, rowId: string, field: string): Beside | undefined {
    return (
      this.#named(table, rowId, field) ??
      this.#beside.get(key(table, rowId))?.find((entry) => entry.field === field)
    );
  }

  /** {@link Calls}, {@link Reads}: the fields the record names and those beside them, in one view. */
  async #ask(): Promise<void> {
    const asked: { named: Asked; value: Value | undefined; row: boolean }[] = [];
    const beside = this.#besides.map((field) => ({ ...field, ranged: false, row: undefined }));
    for (const named of [...this.fields, ...beside]) {
      const row = await this.row(named.table, named.rowId);
      if (row === null && named.row === undefined) continue;
      const from = this.prepared?.from?.find(({ field }) => field === named.ref);
      asked.push({
        named,
        value:
          from !== undefined
            ? from.value
            : row === null
              ? undefined
              : Bases.#value(row, named.field),
        row: row !== null,
      });
    }
    const based = await this.#views(asked);
    asked.forEach(({ named, row }, at) => {
      if (row) this.#based.set(named.ref, Promise.resolve(based[at] ?? Bases.#missing()));
    });
  }

  static #missing(this: void): never {
    throw hostedError("EMBEDDED_INVARIANT", "a field view answered fewer fields than it was asked");
  }

  async #base(
    table: string,
    rowId: string,
    field: string,
    value: Value | undefined,
  ): Promise<Based> {
    const viewing = this.#viewing(table, rowId, field);
    return viewing === undefined
      ? { started: false, value, through: value }
      : await this.#view(viewing, value);
  }

  /** {@link Snapshot} */
  async #read(entered: boolean, fields: FunctionArgs<Viewer>["fields"]): Promise<Seen[]> {
    if (fields.length === 0) return [];
    const { view } = this.installation.component.fields;
    const args = { entered, fields, inserting: this.inserting };
    const asked = entered
      ? await this.ctx.runQuery(view, args)
      : await this.ctx.runQuery(view, args, { useStaleSnapshot: true });
    return asked.fields;
  }

  /** {@link Snapshot}, {@link Runs} */
  async #caught(): Promise<void> {
    if (!this.#behind) return;
    if (this.log === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a run's record read behind records no push logs");
    Transport.why("logged");
    const handed = await this.log();
    for (const { ref } of this.fields) {
      const held = handed.get(ref);
      if (held !== undefined)
        this.#tails.set(ref, (this.#tails.get(ref) ?? new Handed()).merge(held.wire));
    }
    this.#behind = false;
  }

  /** {@link Snapshot} */
  #kept<Viewed extends { read?: Read | undefined }>(view: Viewed): Viewed {
    if (view.read !== undefined) this.#unmetered = Meter.more(this.#unmetered, view.read);
    return view;
  }

  /** {@link Rendered}, {@link Calls}: of every field `asked` names, in one view ({@link Room}). */
  async rendered(
    asked: readonly { table: string; rowId: string; field: string }[],
  ): Promise<Cut[][]> {
    const named = asked.map(({ table, rowId, field }) => this.#named(table, rowId, field));
    for (const entry of named) {
      const walked = entry === undefined ? undefined : this.#walked.get(entry.ref);
      if (entry === undefined || walked === undefined) continue;
      this.#walked.delete(entry.ref);
      this.#take(entry.ref, walked.tail);
      this.#rendered.set(entry.ref, walked.rendered);
    }
    const unrendered = new Map(
      named.flatMap((entry) =>
        entry === undefined || this.#rendered.has(entry.ref) ? [] : [[entry.ref, entry] as const],
      ),
    );
    if (unrendered.size > 0) await this.#caught();
    const at = this.ctx.meta.getSnapshotTs();
    const viewing = new Map<string, Ask>();
    for (const [ref, { table, field, row }] of unrendered) {
      const tail = this.#tails.get(ref)?.wire;
      viewing.set(ref, {
        field: ref,
        kind: this.installation.kinds.get(table)?.get(field),
        row,
        at,
        ...(tail === undefined ? {} : { tail }),
      });
    }
    let pending = [...viewing];
    let entered = false;
    while (pending.length > 0) {
      const views = await this.#read(
        entered,
        pending.map(([, ask]) => ask),
      );
      const again: typeof pending = [];
      for (const [k, [ref, ask]] of pending.entries()) {
        const view = views[k] ?? Bases.#missing();
        if (!entered && (view.unstated || (view.rendered === undefined && !view.below))) {
          again.push([ref, ask]);
          continue;
        }
        const kept = entered ? view : this.#kept(view);
        this.named(kept.named ?? []);
        this.#take(ref, kept.tail);
        this.#rendered.set(ref, kept.rendered ?? []);
      }
      pending = again;
      entered = true;
    }
    return named.map((entry) =>
      entry === undefined ? [] : (this.#rendered.get(entry.ref) ?? Bases.#missing()),
    );
  }

  /** {@link Reads}: what the record's write of `pushed` renders as authored, its row applied over
   * the head its run reads, in lineage ids as its device spells the argument; none where the field
   * passed the record's frontier or of a row the snapshot does not hold, which its call inserts. */
  async authored(pushed: {
    readonly table: string;
    readonly rowId: string;
    readonly field: string;
  }): Promise<Value | undefined> {
    const { table, rowId, field } = pushed;
    if (this.#named(table, rowId, field) === undefined) return undefined;
    const row = await this.row(table, rowId);
    if (row === null) return undefined;
    const { value, through, below } = await this.based(table, rowId, field, row);
    if (below === true) return undefined;
    return this.#device(table, field, value, through);
  }

  /** {@link Faithful}; `restored`, a field a restore wrote last, is judged by the record's row
   * applied at its frontier, the view its device built the restore's edit at, so its row merges
   * only where it is that edit ({@link Patch}). */
  async faithful(
    pushed: { readonly table: string; readonly rowId: string; readonly field: string },
    rowId: string,
    row: GenericDocument | null,
    expected: Value | undefined,
    restored = false,
  ): Promise<boolean> {
    const { table, field } = pushed;
    const kind = this.installation.kinds.get(table)?.get(field);
    const named = this.#named(table, pushed.rowId, field);
    if (kind === undefined || named === undefined) return false;
    const {
      value,
      through: head,
      below,
    } = row === null ? await this.#absent(named) : await this.based(table, rowId, field, row);
    if (this.#unseeded.has(named.ref) || below === true) return false;
    if (restored && !this.#framed.has(named.ref)) await this.frame([{ pushed, row }]);
    const lineaged = restored ? this.#framed.get(named.ref) : head;
    if (restored && lineaged === undefined) return false;
    const through = lineaged === undefined ? undefined : await this.hosting(table, field, lineaged);
    return Same.present(kind, this.#device(table, field, value, through), expected);
  }

  /** {@link Patch}: each of the record's rows of `asked` applied at its frontier, in one view, in
   * lineage ids; none where a floor passed the frontier, or of a row the snapshot does not hold. */
  async frame(
    asked: readonly {
      readonly pushed: { readonly table: string; readonly rowId: string; readonly field: string };
      readonly row: GenericDocument | null;
    }[],
  ): Promise<void> {
    const framing: { named: RecordField; value: Value | undefined }[] = [];
    for (const { pushed, row } of asked) {
      const named = this.#named(pushed.table, pushed.rowId, pushed.field);
      if (named === undefined || this.#framed.has(named.ref)) continue;
      this.#framed.set(named.ref, undefined);
      if (row === null) continue;
      const from = this.prepared?.from?.find(({ field }) => field === named.ref);
      framing.push({
        named,
        value: from !== undefined ? from.value : Bases.#value(row, named.field),
      });
    }
    if (framing.length === 0) return;
    await this.#caught();
    const seen = await this.#read(
      true,
      framing.map(({ named, value }) => ({ ...this.#asking(true, named, value), framed: true })),
    );
    for (const [at, { named, value }] of framing.entries()) {
      const view = seen[at] ?? Bases.#missing();
      this.named(view.named ?? []);
      this.#take(named.ref, view.tail);
      if (!view.below && view.through !== undefined)
        this.#framed.set(named.ref, Cuts.apply(value, view.through));
    }
  }

  /** {@link Reads}: `through` as the device's handler wrote it, each item the record's row
   * placed written new, without an `_id` ({@link Reads}), over the render `value` holds. */
  #device(
    table: string,
    field: string,
    value: Value | undefined,
    through: Value | undefined,
  ): Value | undefined {
    const kind = this.installation.kinds.get(table)?.get(field);
    return kind === undefined ? through : (new Unminted(kind, value).written(through) ?? through);
  }

  async #view(named: Beside, value: Value | undefined): Promise<Based> {
    const seen = this.#viewed.get(named.ref) ?? Bases.#missing();
    return await this.#moved(named.table, named.field, value, seen);
  }

  async #absent(named: RecordField): Promise<Based> {
    await (this.#asked ??= this.#ask());
    const seen = this.#viewed.get(named.ref) ?? Bases.#missing();
    return await this.#moved(named.table, named.field, undefined, seen);
  }

  /** {@link Stated}, {@link Adopted}, {@link Unplaced}, {@link Calls} */
  async #views(asked: readonly { named: Asked; value: Value | undefined }[]): Promise<Based[]> {
    const ask = (entered: boolean, of: typeof asked) =>
      of.map(({ named, value }) => this.#asking(entered, named, value));
    const answered = new Map<(typeof asked)[number], Seen>();
    const walked = new Set<(typeof asked)[number]>();
    let pending = asked;
    let entered = false;
    while (pending.length > 0) {
      if (entered) await this.#caught();
      const prepared = entered ? undefined : this.prepared?.seen;
      const seen =
        prepared === undefined
          ? undefined
          : new Map(prepared.map(({ field, view }) => [field, view]));
      const views =
        seen === undefined
          ? await this.#read(entered, ask(entered, pending))
          : pending.map(({ named }) => seen.get(named.ref) ?? Bases.#missing());
      const again: (typeof asked)[number][] = [];
      for (const [at, entry] of pending.entries()) {
        const view = views[at] ?? Bases.#missing();
        if (seen !== undefined) walked.add(entry);
        this.named(view.named ?? []);
        if (view.differs === true) this.#take(entry.named.ref, this.#kept(view).tail);
        if (!entered && (view.differs === true || view.unstated || view.lagged)) again.push(entry);
        else answered.set(entry, entered ? view : this.#kept(view));
      }
      pending = again;
      entered = true;
    }
    const out: Based[] = [];
    for (const entry of asked)
      out.push(
        await this.#settled(
          entry.named,
          entry.value,
          answered.get(entry) ?? Bases.#missing(),
          walked.has(entry),
        ),
      );
    return out;
  }

  /** {@link Stated}, {@link Adopted}: the view of `named` over `value`, the field as the record's
   * run found it. */
  #asking(entered: boolean, named: Asked, value: Value | undefined): Ask {
    const { table, rowId, field, ref, row, seed } = named;
    const tail = this.#tails.get(ref)?.wire;
    const placed = !entered || value === undefined ? undefined : this.placed(table, field, value);
    return {
      field: ref,
      kind: this.installation.kinds.get(table)?.get(field),
      holds: {
        digest: this.digest(ref, value),
        ...(seed === undefined ? {} : { seed }),
        ...(entered
          ? {
              carried: {
                ...(placed === undefined ? {} : { value: placed.value }),
                ...(placed === undefined || placed.ids.length === 0 ? {} : { ids: placed.ids }),
              },
            }
          : {}),
      },
      ...(entered ? {} : { at: this.ctx.meta.getSnapshotTs() }),
      ...(tail === undefined ? {} : { tail }),
      ...(row === undefined ? { dot: this.#dot, owner: { table, rowId } } : { row }),
    };
  }

  /** {@link Reads}: the record's writer and counter, which every row it names carries. */
  get #dot(): { writer: ArrayBuffer; counter: number } | undefined {
    const first = this.fields[0];
    if (first === undefined) return undefined;
    const { writer, counter } = Bases.#decode(first.row);
    return { writer: Bytes.buffer(writer.bytes), counter };
  }

  /** {@link Walk}: a walk's render and tail reach the record only once it renders. */
  async #settled(
    named: Asked,
    value: Value | undefined,
    view: Seen,
    walked: boolean,
  ): Promise<Based> {
    const { table, rowId, field, ref, ranged } = named;
    const kind = this.installation.kinds.get(table)?.get(field);
    if (view.unstated)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a row's frontier names a row never logged");
    if (walked && view.rendered !== undefined)
      this.#walked.set(ref, { rendered: view.rendered, tail: view.tail });
    else this.#take(ref, view.tail);
    if (view.adopted !== undefined)
      this.#adopted.push({ table, rowId, field, ref, kind, step: view.adopted });
    if (view.unseeded === true) this.#unseeded.add(ref);
    if (view.full && ranged)
      throw inadmissible("limitExceeded", `${table}.${field} holds too much to fold a range over`);
    if (!walked && view.rendered !== undefined) this.#rendered.set(ref, view.rendered);
    const { started, cuts, through, below, chained } = view;
    const answered = {
      field: ref,
      started,
      cuts,
      below,
      ...(through === undefined ? {} : { through }),
      ...(chained === undefined ? {} : { chained }),
    };
    this.#viewed.set(ref, answered);
    return await this.#moved(table, field, value, answered);
  }

  static #value(this: void, row: GenericDocument, field: string): Value | undefined {
    return fieldValue(row, field);
  }

  async #moved(
    table: string,
    field: string,
    value: Value | undefined,
    { started, cuts, through, below, chained }: Viewed,
  ): Promise<Based> {
    const moved = Cuts.apply(value, cuts);
    const held = moved === undefined ? undefined : await this.hosting(table, field, moved);
    if (below) return { started: true, value: held, through: moved, below: true };
    return {
      started: started || value !== undefined,
      value: held,
      through:
        through === undefined ? moved : Cuts.apply(chained === true ? moved : value, through),
    };
  }
}
