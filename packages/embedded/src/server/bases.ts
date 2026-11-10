import type {
  FunctionArgs,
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
import type { ReplayView, Viewed } from "../component/viewed";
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
import type { Join } from "../../../../docs/spec/mutations/nested.yaml";

type Ctx = Pick<GenericMutationCtx<GenericDataModel>, "db" | "meta" | "runQuery" | "runMutation">;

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
  readonly #looked = new Map<string, Promise<readonly string[]>>();
  #entered: boolean;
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
    entered: boolean,
    tails: readonly { field: string; tail: Tailed }[],
    private readonly views?: (table: string, rowId: string) => Promise<ReplayView[]>,
  ) {
    this.#entered = entered;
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

  /** {@link Join} */
  async hand(
    read: (table: string, rowId: string) => Promise<GenericDocument | null>,
  ): Promise<ReplayView[]> {
    const out: ReplayView[] = [];
    for (const { table, rowId, field, ref } of this.fields) {
      const row = await read(table, rowId);
      if (row === null) continue;
      await this.based(table, rowId, field, row);
      const viewed = this.#viewed.get(ref);
      if (viewed !== undefined) out.push({ table, rowId, name: field, viewed });
    }
    return out;
  }

  /** {@link Join} */
  async #look(table: string, rowId: string): Promise<readonly string[]> {
    const { views } = this;
    if (views === undefined) return [];
    const at = key(table, rowId);
    const held = this.#looked.get(at);
    if (held !== undefined) return await held;
    const looked = views(table, rowId).then((found) =>
      found.map(({ name, viewed }) => {
        this.#viewed.set(viewed.field, viewed);
        return name;
      }),
    );
    this.#looked.set(at, looked);
    return await looked;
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
        return row;
      }
    }
    const id = this.ctx.db.normalizeId(table, rowId);
    return id === null ? null : await this.ctx.db.get(table, id);
  }

  /** {@link Snapshot} */
  get unmetered(): Read {
    return this.#unmetered;
  }

  /** {@link Removed} */
  async overlay(table: string, row: GenericDocument): Promise<Record<string, Value | undefined>> {
    const rowId = typeof row._id === "string" ? row._id : "";
    const out: Record<string, Value | undefined> = {};
    const names = [
      ...(this.#fields.get(key(table, rowId)) ?? []).map(({ field }) => field),
      ...(await this.#look(table, rowId)),
    ];
    for (const field of names) out[field] = (await this.based(table, rowId, field, row)).value;
    return out;
  }

  async based(table: string, rowId: string, field: string, row: GenericDocument): Promise<Based> {
    const ref = Lineage.ref(table, rowId, field);
    const held = this.#based.get(ref);
    if (held !== undefined) return await held;
    const value = Bases.#value(row, field);
    const based = this.#base(table, rowId, field, ref, value);
    this.#based.set(ref, based);
    return await based;
  }

  async #base(
    table: string,
    rowId: string,
    field: string,
    ref: string,
    value: Value | undefined,
  ): Promise<Based> {
    await this.#look(table, rowId);
    const seen = this.#viewed.get(ref);
    if (seen !== undefined) return await this.#moved(table, field, value, seen);
    const named = this.#fields.get(key(table, rowId))?.find((entry) => entry.field === field);
    return named === undefined
      ? { started: false, value, through: value }
      : await this.#view(named, value);
  }

  /** {@link Snapshot} */
  async #read(args: Omit<FunctionArgs<Installation["component"]["fields"]["view"]>, "entered">) {
    const { view } = this.installation.component.fields;
    return await this.ctx.runQuery(view, { ...args, entered: false }, { useStaleSnapshot: true });
  }

  /** {@link Snapshot} */
  #kept<Viewed extends { read?: Read | undefined }>(view: Viewed): Viewed {
    if (view.read !== undefined) this.#unmetered = Meter.more(this.#unmetered, view.read);
    return view;
  }

  /** {@link Rendered} */
  async rendered(table: string, rowId: string, field: string): Promise<Cut[]> {
    const named = this.#fields.get(key(table, rowId))?.find((held) => held.field === field);
    if (named?.row === undefined) return [];
    const { ref, after, row } = named;
    const tail = this.#tails.get(ref)?.wire;
    const view = this.#kept(
      await this.#read({
        field: ref,
        kind: this.installation.kinds.get(table)?.get(field),
        after,
        row,
        render: true,
        ...(tail === undefined ? {} : { tail }),
      }),
    );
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
    const named = this.#fields.get(key(table, pushed.rowId))?.find((held) => held.field === field);
    if (kind === undefined || named === undefined) return false;
    const { through: lineaged, below } =
      row === null
        ? await this.#view(
            { ...named, rowId, ref: Lineage.ref(table, rowId, field) },
            undefined,
            true,
          )
        : await this.based(table, rowId, field, row);
    const through = lineaged === undefined ? undefined : await this.hosting(table, field, lineaged);
    return below !== true && Same.value(kind, through, expected);
  }

  /** {@link Stated}, {@link Adopted}, {@link Unplaced} */
  async #view(named: RecordField, value: Value | undefined, absent = false): Promise<Based> {
    const { table, rowId, field, ref, after, row, ranged } = named;
    const seen = this.#viewed.get(ref);
    if (seen !== undefined) return await this.#moved(table, field, value, seen);
    const kind = this.installation.kinds.get(table)?.get(field);
    let held = value;
    const known = held === undefined ? undefined : this.lineaged(table, field, held);
    let carried: { value?: Value } | undefined =
      held === undefined ? {} : known === undefined ? undefined : { value: known };
    const ask = async (entered: boolean) => {
      const tail = this.#tails.get(ref)?.wire;
      const args = {
        field: ref,
        kind,
        after,
        holds: {
          digest: hashValue(Domain.PLAIN, held ?? null),
          ...(carried === undefined ? {} : { carried }),
          ...(entered ? {} : { at: this.ctx.meta.getSnapshotTs() }),
        },
        ...(tail === undefined ? {} : { tail }),
        ...(row === undefined ? {} : { row }),
      };
      return entered
        ? await this.ctx.runQuery(this.installation.component.fields.view, {
            ...args,
            entered: true,
          })
        : await this.#read(args);
    };
    const adopting = async (asked: Awaited<ReturnType<typeof ask>>) => {
      if (asked.differs !== true) return asked;
      this.#take(ref, this.#kept(asked).tail);
      held = absent ? undefined : await this.#current(table, rowId, field);
      carried = held === undefined ? {} : { value: await this.lineage(table, field, held, ref) };
      return await ask(true);
    };
    let view = await ask(false);
    if (view.differs === true) view = await adopting(view);
    else if (view.unstated || view.lagged) view = await adopting(await ask(true));
    else this.#kept(view);
    if (view.unstated)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a row's frontier names a row never logged");
    this.#take(ref, view.tail);
    if (view.adopted !== undefined)
      this.#adopted.push({ table, rowId, field, ref, kind, step: view.adopted });
    if (view.full && ranged)
      throw inadmissible("limitExceeded", `${table}.${field} holds too much to fold a range over`);
    const { started, cuts, through, below } = view;
    const answered = {
      field: ref,
      started,
      cuts,
      below,
      ...(through === undefined ? {} : { through }),
    };
    this.#viewed.set(ref, answered);
    return await this.#moved(table, field, held, answered);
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
