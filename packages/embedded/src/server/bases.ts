import { Rows } from "../lib/rows";
import type {
  FunctionArgs,
  FunctionReturnType,
  GenericDataModel,
  GenericDocument,
  GenericMutationCtx,
} from "convex/server";
import { type Value } from "convex/values";

import { Engine } from "../component/engine";
import { Meter, type Read } from "../component/meter";
import { Domain } from "../lib/domain";
import { EmbeddedError, hostedError, inadmissible } from "../lib/error";
import { hashValue } from "../lib/hash";
import { arrayBuffer } from "../component/sequenced/bytes";
import { type Cut, applyCuts } from "../component/sequenced/cut";
import { Handed } from "../component/sequenced/handed";
import type { Tailed } from "../component/sequenced/tail";
import { Lineage, type Named, type Positions } from "../component/sequenced/lineage";
import { logRanged } from "../component/sequenced/log";
import { samePresent } from "../component/sequenced/same";
import type { Shows } from "../component/sequenced/shows";
import { fieldValue } from "../schema/field";
import { Row } from "../sequence/fold/row";
import { HeldKind } from "./held";
import type { Installation } from "./installation";
import type { Snapped } from "./snapped";
import type { Viewed } from "../component/viewed";
import { Unminted } from "./unminted";
import type {
  Adopted,
  Entrusted,
  Faithful,
  Hold,
  Reads,
  Rendered,
  Snapshot,
  Stated,
  Unplaced,
  Digested,
} from "../../../../docs/spec/fields/log.yaml";
import type { Seated } from "../../../../docs/spec/mutations/nested.yaml";
import type { Writer } from "../../../../docs/spec/mutations/admission.yaml";
import type { Calls, Owned } from "../../../../docs/spec/mutations/replay.yaml";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";

type Ctx = Pick<GenericMutationCtx<GenericDataModel>, "db" | "meta" | "runQuery" | "runMutation">;

type Viewer = Installation["component"]["fields"]["view"];
export type Seen = FunctionReturnType<Viewer>["fields"][number] & { readonly unseeded?: true };
type Ask = FunctionArgs<Viewer>["fields"][number];
type Entrust = NonNullable<Ask["entrusted"]>;

export interface RecordField {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly ref: string;
  readonly row: ArrayBuffer;
  readonly ranged: boolean;
  /** {@link Stated} */
  readonly delta?: { readonly derived: Uint8Array | undefined } | undefined;
  readonly tail?: Tailed | undefined;
  /** {@link Digested} */
  readonly seed?: string | undefined;
  /** {@link Entrusted} */
  readonly argued?: { readonly cap?: string | undefined; readonly upTo?: bigint | undefined };
}

/** {@link Reads} */
export interface Beside {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly ref: string;
}

type Asked = Pick<RecordField, "table" | "rowId" | "field" | "ref" | "ranged" | "seed"> & {
  readonly row?: ArrayBuffer | undefined;
};

export interface Compiled {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly ref: string;
  readonly kind: unknown;
  readonly step: {
    readonly digest: Shows;
    readonly row?: ArrayBuffer | undefined;
  };
}

export interface Based {
  readonly started: boolean;
  readonly value: Value | undefined;
  readonly through: Value | undefined;
  readonly below?: boolean;
}

/** {@link Reads}, {@link Snapshot} */
export class Bases {
  /** {@link Stated} */
  #filed: { readonly form: "first" | "second"; readonly fields: Rows<RecordField[]> };
  readonly #beside = new Rows<Beside[]>();
  readonly #based = new Map<string, Promise<Based>>();
  /** {@link Patch} */
  readonly #framed = new Map<string, Value | undefined>();
  readonly #adopted: Compiled[] = [];
  readonly #tails = new Map<string, Handed>();
  readonly #viewed = new Map<string, Viewed>();
  readonly #rendered = new Map<string, Cut[]>();
  readonly #digests = new Map<string, { value: Value | undefined; digest: string }>();
  /** {@link Digested} */
  readonly #unseeded = new Set<string>();
  #asked: Promise<void> | undefined;
  /** {@link Entrusted} */
  #identity: Promise<string | undefined> | undefined;
  /** {@link Snapshot} */
  readonly #written = new Rows<true>();
  #seated = false;
  #unmetered = Meter.UNREAD;

  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    fields: readonly RecordField[],
    private readonly hosting: (table: string, field: string, value: Value) => Promise<Value>,
    private readonly placed: (
      table: string,
      field: string,
      value: Value,
    ) => { value: Value; ids: Positions[] },
    private readonly named: (pairs: readonly Named[]) => void,
    private readonly row: (table: string, rowId: string) => Promise<GenericDocument | null>,
    private readonly inserting: string[],
    private readonly snapped: Snapped,
    /** {@link Entrusted} */
    private readonly identity: () => Promise<string | undefined>,
  ) {
    this.#filed = { form: "first", fields: Bases.#grouped(fields) };
    for (const one of Bases.beside(installation, fields))
      this.#beside.group(one.table, one.rowId, one);
  }

  static #grouped(this: void, fields: readonly RecordField[]): Rows<RecordField[]> {
    const out = new Rows<RecordField[]>();
    for (const one of fields) out.group(one.table, one.rowId, one);
    return out;
  }

  static #decode<T>(this: void, bytes: ArrayBuffer, decode: (bytes: Uint8Array) => T): T {
    try {
      return decode(new Uint8Array(bytes));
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
      delta?: ArrayBuffer | undefined;
      seed?: string | undefined;
      argument?: string | undefined;
      cap?: string | undefined;
      upTo?: bigint | undefined;
    }[],
    writer: string,
  ): RecordField[] {
    return fields.map(({ table, rowId, field, row, delta, seed, argument, cap, upTo }) => {
      const ref = Lineage.ref(table, rowId, field);
      const decoded = Bases.#decode(row, (bytes) => Row.decode(bytes));
      /** {@link Writer} */
      if (decoded.writer.hex !== writer)
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "a pushed field row names another writer than its record's",
        );
      return {
        table,
        rowId,
        field,
        ref,
        row,
        ranged: logRanged(decoded),
        ...(delta === undefined
          ? {}
          : {
              delta: Bases.#decode(delta, (bytes) => ({
                derived: Engine.derived(new Uint8Array(row), bytes),
              })),
            }),
        ...(seed === undefined ? {} : { seed }),
        ...(argument === undefined ? {} : { argued: { cap, upTo } }),
      };
    });
  }

  /** {@link Reads} */
  static beside(
    this: void,
    installation: Pick<Installation, "kinds">,
    fields: readonly { table: string; rowId: string; field: string }[],
  ): Beside[] {
    const out: Beside[] = [];
    const rows = new Rows<true>();
    const named = new Set(
      fields.map(({ table, rowId, field }) => Lineage.ref(table, rowId, field)),
    );
    for (const { table, rowId } of fields) {
      if (rows.has(table, rowId)) continue;
      rows.set(table, rowId, true);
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

  /** {@link Hold} */
  tails(names: (table: string, rowId: string) => string): { field: string; tail: Tailed }[] {
    return [...this.#tails].map(([ref, tail]) => ({
      field: this.#spelled(ref, names),
      tail: tail.wire,
    }));
  }

  #spelled(ref: string, names: (table: string, rowId: string) => string): string {
    const named = this.fields.find((field) => field.ref === ref);
    return named === undefined
      ? ref
      : Lineage.ref(named.table, names(named.table, named.rowId), named.field);
  }

  /** {@link Seated} */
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

  /** {@link Owned} */
  digest(ref: string, value: Value | undefined): string {
    const held = this.#digests.get(ref);
    if (held !== undefined && held.value === value) return held.digest;
    const digest = hashValue(Domain.PLAIN, value ?? null);
    this.#digests.set(ref, { value, digest });
    return digest;
  }

  #take(ref: string, delta: Tailed): Tailed {
    const held = (this.#tails.get(ref) ?? new Handed()).merge(delta);
    this.#tails.set(ref, held);
    return held.wire;
  }

  get fields(): readonly RecordField[] {
    return [...this.#filed.fields.entries()].flatMap(([, , fields]) => fields);
  }

  get #besides(): readonly Beside[] {
    return [...this.#beside.entries()].flatMap(([, , beside]) => beside);
  }

  get rows(): readonly { table: string; rowId: string }[] {
    return [...this.#filed.fields.entries()].map(([table, rowId]) => ({ table, rowId }));
  }

  /** {@link Snapshot} */
  forget(rows: readonly { table: string; rowId: string }[]): void {
    for (const { table, rowId } of rows) this.#written.set(table, rowId, true);
  }

  names(table: string, rowId: string): boolean {
    return this.#filed.fields.has(table, rowId);
  }

  /** {@link Snapshot} */
  async read(table: string, rowId: string): Promise<GenericDocument | null | undefined> {
    return this.#written.has(table, rowId) ? undefined : await this.snapped.row(table, rowId);
  }

  /** {@link Snapshot} */
  async stand(): Promise<void> {
    await this.snapped.stand();
  }

  /** {@link Snapshot} */
  async keep(table: string, rowId: string): Promise<void> {
    await this.snapped.keep(table, rowId);
  }

  /** {@link Snapshot} */
  learn(table: string, rowId: string, row: GenericDocument | null): void {
    if (!this.#written.has(table, rowId)) this.snapped.learn(table, rowId, row);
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
    for (const { field } of [
      ...(this.#filed.fields.get(table, rowId) ?? []),
      ...(this.#beside.get(table, rowId) ?? []),
    ])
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
    return this.#filed.fields.get(table, rowId)?.find((entry) => entry.field === field);
  }

  /** {@link Stated} */
  async filed({
    table,
    rowId,
    field,
    row,
  }: Pick<RecordField, "table" | "rowId" | "field" | "row">): Promise<{
    row: ArrayBuffer;
    second: boolean;
  }> {
    if (this.fields.some(({ delta }) => delta !== undefined)) await (this.#asked ??= this.#ask());
    return {
      row: this.#named(table, rowId, field)?.row ?? row,
      second: this.#filed.form === "second",
    };
  }

  /** {@link Stated} */
  static #unlogged(this: void): Error {
    return hostedError("EMBEDDED_INVALID_ARGUMENT", "a row's frontier names a row never logged");
  }

  /** {@link Stated} */
  #lower(): void {
    const fields = this.fields.map(({ delta, ...first }) => {
      if (delta === undefined) return first;
      const { derived } = delta;
      if (derived === undefined) throw Bases.#unlogged();
      return { ...first, row: arrayBuffer(derived), ranged: logRanged(Row.decode(derived)) };
    });
    this.#filed = { form: "second", fields: Bases.#grouped(fields) };
  }

  /** {@link Reads} */
  #viewing(table: string, rowId: string, field: string): Beside | undefined {
    return (
      this.#named(table, rowId, field) ??
      this.#beside.get(table, rowId)?.find((entry) => entry.field === field)
    );
  }

  /** {@link Calls}, {@link Reads} */
  async #ask(): Promise<void> {
    const asked: {
      named: Asked;
      value: Value | undefined;
      row: boolean;
      entrusted?: Entrust;
    }[] = [];
    const beside = this.#besides.map((field) => ({ ...field, ranged: false, row: undefined }));
    for (const named of [...this.fields, ...beside]) {
      const row = await this.row(named.table, named.rowId);
      if (row === null && named.row === undefined) continue;
      const value = row === null ? undefined : Bases.#value(row, named.field);
      const entrusted =
        row === null || value === undefined ? undefined : await this.#entrust(named, row);
      asked.push({
        named,
        value,
        row: row !== null,
        ...(entrusted === undefined ? {} : { entrusted }),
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

  /** {@link Entrusted} */
  async #entrust(
    { table, rowId, field }: Asked,
    row: GenericDocument,
  ): Promise<Entrust | undefined> {
    const argued = this.#filed.fields
      .get(table, rowId)
      ?.find((one) => one.field === field && one.argued !== undefined)?.argued;
    if (argued === undefined) return undefined;
    const identity = await (this.#identity ??= this.identity());
    const { cap, upTo } = argued;
    return {
      ...(identity === undefined ? {} : { identity }),
      owner: { table, rowId: typeof row._id === "string" ? row._id : rowId, name: field },
      ...(cap === undefined ? {} : { cap }),
      ...(upTo === undefined ? {} : { upTo }),
    };
  }

  /** {@link Entrusted} */
  static #unentrusted(this: void, { table, field, rowId }: Asked): Error {
    return hostedError(
      "EMBEDDED_REJECTED",
      `${table}.${field} of ${rowId} was named as an argument its caller was never shown.`,
    );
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

  /** {@link Snapshot} */
  #kept<Viewed extends { read?: Read | undefined }>(view: Viewed): Viewed {
    if (view.read !== undefined) this.#unmetered = Meter.more(this.#unmetered, view.read);
    return view;
  }

  /** {@link Rendered}, {@link Calls} */
  async rendered(
    asked: readonly { table: string; rowId: string; field: string }[],
  ): Promise<Cut[][]> {
    const named = asked.map(({ table, rowId, field }) => this.#named(table, rowId, field));
    const unrendered = new Map(
      named.flatMap((entry) =>
        entry === undefined || this.#rendered.has(entry.ref) ? [] : [[entry.ref, entry] as const],
      ),
    );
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

  /** {@link Reads} */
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

  /** {@link Faithful}, {@link Patch} */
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
    return samePresent(kind, this.#device(table, field, value, through), expected);
  }

  /** {@link Patch} */
  async frame(
    asked: readonly {
      readonly pushed: { readonly table: string; readonly rowId: string; readonly field: string };
      readonly row: GenericDocument | null;
    }[],
  ): Promise<void> {
    if (this.fields.some(({ delta }) => delta !== undefined)) await (this.#asked ??= this.#ask());
    const framing: { named: RecordField; value: Value | undefined }[] = [];
    for (const { pushed, row } of asked) {
      const named = this.#named(pushed.table, pushed.rowId, pushed.field);
      if (named === undefined || this.#framed.has(named.ref)) continue;
      this.#framed.set(named.ref, undefined);
      if (row === null) continue;
      framing.push({ named, value: Bases.#value(row, named.field) });
    }
    if (framing.length === 0) return;
    const seen = await this.#read(
      true,
      framing.map(({ named, value }) => ({ ...this.#asking(true, named, value), framed: true })),
    );
    for (const [at, { named, value }] of framing.entries()) {
      const view = seen[at] ?? Bases.#missing();
      this.named(view.named ?? []);
      this.#take(named.ref, view.tail);
      if (!view.below && view.through !== undefined)
        this.#framed.set(named.ref, applyCuts(value, view.through));
    }
  }

  /** {@link Reads} */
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
  async #views(
    first: readonly { named: Asked; value: Value | undefined; entrusted?: Entrust }[],
  ): Promise<Based[]> {
    let asked = first;
    /** {@link Entrusted} */
    const unshown = new Set<(typeof asked)[number]>();
    const ask = (entered: boolean, of: typeof asked) =>
      of.map((entry) => ({
        ...this.#asking(entered, entry.named, entry.value),
        ...(entry.entrusted === undefined || (entered && !unshown.has(entry))
          ? {}
          : { entrusted: entry.entrusted }),
      }));
    const answered = new Map<(typeof asked)[number], Seen>();
    let pending = asked;
    let entered = false;
    while (pending.length > 0) {
      const views = await this.#read(entered, ask(entered, pending));
      const again: (typeof asked)[number][] = [];
      const either = this.fields.some(({ delta }) => delta !== undefined);
      let lacks = false;
      for (const [at, entry] of pending.entries()) {
        const view = views[at] ?? Bases.#missing();
        /** {@link Entrusted} */
        if (view.ungranted === true) {
          if (entered) throw Bases.#unentrusted(entry.named);
          this.#kept(view);
          unshown.add(entry);
          again.push(entry);
          continue;
        }
        this.named(view.named ?? []);
        if (view.differs === true) this.#take(entry.named.ref, this.#kept(view).tail);
        const unheld = view.unstated || (either && view.unplaced === true);
        if (!entered && (view.differs === true || unheld || view.lagged)) again.push(entry);
        else answered.set(entry, entered ? view : this.#kept(view));
        lacks ||= entered && either && unheld;
      }
      if (lacks) {
        this.#lower();
        asked = asked.map((entry) => ({
          ...entry,
          named:
            this.#named(entry.named.table, entry.named.rowId, entry.named.field) ?? entry.named,
        }));
        answered.clear();
        pending = asked;
      } else pending = again;
      entered = true;
    }
    const out: Based[] = [];
    for (const entry of asked)
      out.push(
        await this.#settled(entry.named, entry.value, answered.get(entry) ?? Bases.#missing()),
      );
    return out;
  }

  /** {@link Stated}, {@link Adopted} */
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

  /** {@link Reads} */
  get #dot(): { writer: ArrayBuffer; counter: number } | undefined {
    const first = this.fields[0];
    if (first === undefined) return undefined;
    const { writer, counter } = Bases.#decode(first.row, (bytes) => Row.decode(bytes));
    return { writer: arrayBuffer(writer.bytes), counter };
  }

  /** {@link Rendered}, {@link Adopted} */
  async #settled(named: Asked, value: Value | undefined, view: Seen): Promise<Based> {
    const { table, rowId, field, ref, ranged } = named;
    const kind = this.installation.kinds.get(table)?.get(field);
    if (view.unstated) throw Bases.#unlogged();
    this.#take(ref, view.tail);
    if (view.adopted !== undefined)
      this.#adopted.push({ table, rowId, field, ref, kind, step: view.adopted });
    if (view.unseeded === true) this.#unseeded.add(ref);
    if (view.full && ranged)
      throw inadmissible("limitExceeded", `${table}.${field} holds too much to fold a range over`);
    if (view.rendered !== undefined) this.#rendered.set(ref, view.rendered);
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
    const moved = applyCuts(value, cuts);
    const held = moved === undefined ? undefined : await this.hosting(table, field, moved);
    if (below) return { started: true, value: held, through: moved, below: true };
    return {
      started: started || value !== undefined,
      value: held,
      through: through === undefined ? moved : applyCuts(chained === true ? moved : value, through),
    };
  }
}
