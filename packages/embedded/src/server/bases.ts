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
import { type Cut, Cuts } from "../component/sequenced/cut";
import { Handed } from "../component/sequenced/handed";
import type { Tailed } from "../component/sequenced/tail";
import { Lineage } from "../component/sequenced/lineage";
import { Log } from "../component/sequenced/log";
import { Same } from "../component/sequenced/same";
import { View } from "../component/sequenced/view";
import { fieldValue } from "../schema/field";
import { Row } from "../sequence/fold/row";
import type { Installation } from "./installation";
import type { Viewed } from "../component/viewed";
import { Settle } from "./settle";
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
  Unplaced,
} from "../../../../docs/spec/fields/log.yaml";
import type { Seated } from "../../../../docs/spec/mutations/nested.yaml";
import type { Calls } from "../../../../docs/spec/mutations/replay.yaml";

type Ctx = Pick<GenericMutationCtx<GenericDataModel>, "db" | "meta" | "runQuery" | "runMutation">;

type Viewing = Installation["component"]["fields"]["view"];
type Seen = FunctionReturnType<Viewing>["fields"][number];

export interface RecordField {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly ref: string;
  readonly after: ArrayBuffer;
  readonly row?: ArrayBuffer | undefined;
  readonly ranged: boolean;
  readonly tail?: Tailed | undefined;
}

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
  readonly #based = new Map<string, Promise<Based>>();
  readonly #written: ReadonlySet<string>;
  readonly #adopted: Compiled[] = [];
  readonly #tails: Map<string, Handed>;
  readonly #fresh = new Map<string, Handed>();
  readonly #viewed = new Map<string, Viewed>();
  readonly #rendered = new Map<string, Cut[]>();
  readonly #rows = new Map<string, GenericDocument>();
  #asked: Promise<void> = Promise.resolve();
  #entered = false;
  #seated = false;
  #unmetered = Meter.UNREAD;

  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    fields: readonly RecordField[],
    written: readonly { table: string; rowId: string }[],
    private readonly hosting: (table: string, field: string, value: Value) => Promise<Value>,
    private readonly lineage: (
      table: string,
      field: string,
      value: Value,
      ref: string,
    ) => Promise<Value>,
    private readonly lineaged: (table: string, field: string, value: Value) => Value | undefined,
    tails: readonly { field: string; tail: Tailed }[],
  ) {
    this.#tails = new Map(tails.map(({ field, tail }) => [field, new Handed(tail)]));
    for (const held of fields) {
      const at = key(held.table, held.rowId);
      this.#fields.set(at, [...(this.#fields.get(at) ?? []), held]);
    }
    this.#written = new Set(written.map(({ table, rowId }) => key(table, rowId)));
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
    fields: readonly { table: string; rowId: string; field: string; row: ArrayBuffer }[],
  ): RecordField[] {
    return fields.map(({ table, rowId, field, row }) => {
      const ref = Lineage.ref(table, rowId, field);
      const decoded = Bases.#decode(row);
      return {
        table,
        rowId,
        field,
        ref,
        after: View.of(decoded.frontier).bytes,
        row,
        ranged: Log.ranged(decoded),
      };
    });
  }

  /** {@link Adopted} */
  get adopted(): readonly Compiled[] {
    return this.#adopted;
  }

  /** {@link TailLaw} */
  get tails(): { field: string; tail: Tailed }[] {
    return [...this.#tails].map(([field, tail]) => ({ field, tail: tail.wire }));
  }

  /** {@link Delta}: what the views and adopts of this run added to the tails it was handed. */
  get fresh(): ReadonlyMap<string, Handed> {
    return this.#fresh;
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
    for (const { table, rowId, field } of this.fields) {
      const row = await read(table, rowId);
      if (row === null) continue;
      const { value } = await this.based(table, rowId, field, row);
      const held = Bases.#value(row, field);
      if (hashValue(Domain.PLAIN, value ?? null) !== hashValue(Domain.PLAIN, held ?? null))
        out.push({ table, rowId, field, value });
    }
    this.#seated = true;
    return out;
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

  /** {@link Snapshot}, {@link Fence} */
  async read(table: string, rowId: string): Promise<GenericDocument | null> {
    if (this.stale(table, rowId)) {
      const { row, at } = await this.ctx.runQuery(
        Settle.ROW,
        { table, id: rowId },
        { useStaleSnapshot: true },
      );
      if (row !== null && at === this.ctx.meta.getSnapshotTs()) {
        this.#unmetered = Meter.more(this.#unmetered, {
          databaseQueries: 1,
          documentsRead: 1,
          bytesRead: DocumentSize.value(row),
        });
        this.hold(table, [row]);
        return row;
      }
    }
    const id = this.ctx.db.normalizeId(table, rowId);
    const row = id === null ? null : await this.ctx.db.get(table, id);
    if (row !== null) this.hold(table, [row]);
    return row;
  }

  /** {@link Calls}: rows a read handed the run, which its next view asks for without reading. */
  hold(table: string, rows: readonly GenericDocument[]): void {
    for (const row of rows) {
      const at = key(table, typeof row._id === "string" ? row._id : "");
      if (this.#fields.has(at) && !this.#rows.has(at)) this.#rows.set(at, row);
    }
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
    for (const { field } of this.#fields.get(key(table, rowId)) ?? [])
      out[field] = (await this.based(table, rowId, field, row)).value;
    return out;
  }

  async based(table: string, rowId: string, field: string, row: GenericDocument): Promise<Based> {
    const ref = Lineage.ref(table, rowId, field);
    const held = this.#based.get(ref);
    if (held !== undefined) return await held;
    if (this.#named(table, rowId, field) !== undefined) {
      this.hold(table, [row]);
      this.#asked = this.#asked.then(async () => await this.#ask());
      await this.#asked;
      const asked = this.#based.get(ref);
      if (asked !== undefined) return await asked;
    }
    const value = Bases.#value(row, field);
    const based = this.#base(table, rowId, field, value);
    this.#based.set(ref, based);
    return await based;
  }

  #named(table: string, rowId: string, field: string): RecordField | undefined {
    return this.#fields.get(key(table, rowId))?.find((entry) => entry.field === field);
  }

  /** {@link Calls} */
  async #ask(): Promise<void> {
    const asked = this.fields.flatMap((named) => {
      const row = this.#rows.get(key(named.table, named.rowId));
      return this.#based.has(named.ref) || row === undefined
        ? []
        : [{ named, value: Bases.#value(row, named.field) }];
    });
    if (asked.length === 0) return;
    const based = await this.#views(asked, false);
    asked.forEach(({ named }, at) => {
      this.#based.set(named.ref, Promise.resolve(based[at] ?? Bases.#missing()));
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
    const named = this.#named(table, rowId, field);
    return named === undefined
      ? { started: false, value, through: value }
      : await this.#view(named, value);
  }

  /** {@link Snapshot} */
  async #read(entered: boolean, fields: FunctionArgs<Viewing>["fields"]): Promise<Seen[]> {
    if (fields.length === 0) return [];
    const { view } = this.installation.component.fields;
    const asked = entered
      ? await this.ctx.runQuery(view, { entered, fields })
      : await this.ctx.runQuery(view, { entered, fields }, { useStaleSnapshot: true });
    return asked.fields;
  }

  /** {@link Snapshot} */
  #kept<Viewed extends { read?: Read | undefined }>(view: Viewed): Viewed {
    if (view.read !== undefined) this.#unmetered = Meter.more(this.#unmetered, view.read);
    return view;
  }

  /** {@link Rendered}, {@link Calls} */
  async rendered(table: string, rowId: string, field: string): Promise<Cut[]> {
    const named = this.#named(table, rowId, field);
    if (named?.row === undefined) return [];
    const { ref, after, row } = named;
    const held = this.#rendered.get(ref);
    if (held !== undefined) return held;
    const tail = this.#tails.get(ref)?.wire;
    const [view] = await this.#read(true, [
      {
        field: ref,
        kind: this.installation.kinds.get(table)?.get(field),
        after,
        row,
        ...(tail === undefined ? {} : { tail }),
      },
    ]);
    if (view === undefined) return Bases.#missing();
    this.#take(ref, view.tail);
    return view.rendered ?? [];
  }

  /** {@link Faithful} */
  async faithful(
    pushed: { readonly table: string; readonly rowId: string; readonly field: string },
    rowId: string,
    row: GenericDocument | null,
    expected: Value | undefined,
  ): Promise<boolean> {
    const { table, field } = pushed;
    const kind = this.installation.kinds.get(table)?.get(field);
    const named = this.#named(table, pushed.rowId, field);
    if (kind === undefined || named === undefined) return false;
    const { through: lineaged, below } =
      row === null
        ? await this.#absent({ ...named, rowId, ref: Lineage.ref(table, rowId, field) })
        : await this.based(table, rowId, field, row);
    const through = lineaged === undefined ? undefined : await this.hosting(table, field, lineaged);
    return below !== true && Same.value(kind, through, expected);
  }

  async #view(named: RecordField, value: Value | undefined): Promise<Based> {
    const seen = this.#viewed.get(named.ref);
    if (seen !== undefined) return await this.#moved(named.table, named.field, value, seen);
    const [based] = await this.#views([{ named, value }], false);
    return based ?? Bases.#missing();
  }

  async #absent(named: RecordField): Promise<Based> {
    const seen = this.#viewed.get(named.ref);
    if (seen !== undefined) return await this.#moved(named.table, named.field, undefined, seen);
    const [based] = await this.#views([{ named, value: undefined }], true);
    return based ?? Bases.#missing();
  }

  /** {@link Stated}, {@link Adopted}, {@link Unplaced}, {@link Calls} */
  async #views(
    asked: readonly { named: RecordField; value: Value | undefined }[],
    absent: boolean,
  ): Promise<Based[]> {
    const held = asked.map(({ named, value }) => {
      const known =
        value === undefined ? undefined : this.lineaged(named.table, named.field, value);
      const carried: { value?: Value } | undefined =
        value === undefined ? {} : known === undefined ? undefined : { value: known };
      return { named, value, carried, adopting: false };
    });
    const ask = (entered: boolean, of: typeof held) =>
      of.map(({ named, value, carried }) => {
        const { table, field, ref, after, row } = named;
        const tail = this.#tails.get(ref)?.wire;
        const at = this.ctx.meta.getSnapshotTs();
        return {
          field: ref,
          kind: this.installation.kinds.get(table)?.get(field),
          after,
          holds: {
            digest: hashValue(Domain.PLAIN, value ?? null),
            ...(carried === undefined ? {} : { carried }),
            ...(entered ? {} : { at }),
          },
          ...(entered ? {} : { at }),
          ...(tail === undefined ? {} : { tail }),
          ...(row === undefined ? {} : { row }),
        };
      });
    const answered = new Map<(typeof held)[number], Seen>();
    let pending = held;
    let entered = false;
    while (pending.length > 0) {
      const views = await this.#read(entered, ask(entered, pending));
      const again: typeof held = [];
      for (const [at, entry] of pending.entries()) {
        const view = views[at] ?? Bases.#missing();
        const { table, rowId, field, ref } = entry.named;
        if (view.differs === true && !entry.adopting) {
          this.#take(ref, this.#kept(view).tail);
          entry.value = absent ? undefined : await this.#current(table, rowId, field);
          entry.carried =
            entry.value === undefined
              ? {}
              : { value: await this.lineage(table, field, entry.value, ref) };
          entry.adopting = true;
          again.push(entry);
        } else if (!entered && (view.unstated || view.lagged)) again.push(entry);
        else answered.set(entry, entered ? view : this.#kept(view));
      }
      pending = again;
      entered = true;
    }
    const out: Based[] = [];
    for (const entry of held)
      out.push(
        await this.#settled(entry.named, entry.value, answered.get(entry) ?? Bases.#missing()),
      );
    return out;
  }

  async #settled(named: RecordField, value: Value | undefined, view: Seen): Promise<Based> {
    const { table, rowId, field, ref, ranged } = named;
    const kind = this.installation.kinds.get(table)?.get(field);
    if (view.unstated)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a row's frontier names a row never logged");
    this.#take(ref, view.tail);
    if (view.adopted !== undefined)
      this.#adopted.push({ table, rowId, field, ref, kind, step: view.adopted });
    if (view.full && ranged)
      throw inadmissible("limitExceeded", `${table}.${field} holds too much to fold a range over`);
    if (view.rendered !== undefined) this.#rendered.set(ref, view.rendered);
    const { started, cuts, through, below } = view;
    const answered = {
      field: ref,
      started,
      cuts,
      below,
      ...(through === undefined ? {} : { through }),
    };
    this.#viewed.set(ref, answered);
    return await this.#moved(table, field, value, answered);
  }

  /** {@link Adopted} */
  async #current(table: string, rowId: string, field: string): Promise<Value | undefined> {
    const id = this.ctx.db.normalizeId(table, rowId);
    const row = id === null ? null : await this.ctx.db.get(table, id);
    return row === null ? undefined : Bases.#value(row, field);
  }

  static #value(this: void, row: GenericDocument, field: string): Value | undefined {
    return fieldValue(row, field) as Value | undefined;
  }

  async #moved(
    table: string,
    field: string,
    value: Value | undefined,
    { started, cuts, through, below }: Viewed,
  ): Promise<Based> {
    const moved = Cuts.apply(value, cuts);
    const held = moved === undefined ? undefined : await this.hosting(table, field, moved);
    if (below) return { started: true, value: held, through: moved, below: true };
    return {
      started: started || value !== undefined,
      value: held,
      through: through === undefined ? moved : Cuts.apply(value, through),
    };
  }
}
