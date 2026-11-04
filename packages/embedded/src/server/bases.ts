import type { GenericDataModel, GenericDocument, GenericMutationCtx } from "convex/server";
import { type Value } from "convex/values";
import { makeFunctionReference } from "convex/server";

import { inadmissible } from "../lib/error";
import { Cuts } from "../component/sequenced/cut";
import { Lineage } from "../component/sequenced/lineage";
import { View } from "../component/sequenced/view";
import { fieldValue } from "../schema/field";
import { Row } from "../sequence/fold/row";
import type { Installation } from "./installation";
import { Settle } from "./settle";
import type { Reads, Snapshot } from "../../../../docs/spec/fields/log.yaml";

type Ctx = Pick<GenericMutationCtx<GenericDataModel>, "db" | "runQuery">;

export interface RecordField {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly ref: string;
  readonly after: ArrayBuffer;
  readonly own: readonly ArrayBuffer[];
  readonly ranged: boolean;
}

export interface Based {
  readonly started: boolean;
  readonly value: Value | undefined;
}

const key = (table: string, rowId: string): string => `${table}\u0000${rowId}`;

const ROW = makeFunctionReference<"query", { table: string; id: string }, GenericDocument | null>(
  Settle.ROW,
);

/** {@link Reads}, {@link Snapshot} */
export class Bases {
  readonly #fields = new Map<string, RecordField[]>();
  readonly #based = new Map<string, Promise<Based>>();
  readonly #written: ReadonlySet<string>;
  #entered: boolean;

  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    fields: readonly RecordField[],
    written: readonly { table: string; rowId: string }[],
    private readonly hosting: (table: string, field: string, value: Value) => Promise<Value>,
    entered: boolean,
  ) {
    this.#entered = entered;
    for (const held of fields) {
      const at = key(held.table, held.rowId);
      this.#fields.set(at, [...(this.#fields.get(at) ?? []), held]);
    }
    this.#written = new Set(written.map(({ table, rowId }) => key(table, rowId)));
  }

  static named(
    this: void,
    fields: readonly { table: string; rowId: string; field: string; row: ArrayBuffer }[],
    own: readonly { field: string; row: ArrayBuffer }[],
  ): RecordField[] {
    return fields.map(({ table, rowId, field, row }) => {
      const ref = Lineage.ref(table, rowId, field);
      const decoded = Row.decode(new Uint8Array(row));
      return {
        table,
        rowId,
        field,
        ref,
        after: View.of(decoded.frontier).bytes,
        own: own.filter((held) => held.field === ref).map((held) => held.row),
        ranged: decoded.ops.some(({ form }) =>
          form.kind === "delete" || form.kind === "mark"
            ? form.first.writer.hex !== form.last.writer.hex || form.first.clock !== form.last.clock
            : false,
        ),
      };
    });
  }

  get fields(): readonly RecordField[] {
    return [...this.#fields.values()].flat();
  }

  get rows(): readonly { table: string; rowId: string }[] {
    return [...this.#fields.values()].flatMap((held) =>
      held[0] === undefined ? [] : [{ table: held[0].table, rowId: held[0].rowId }],
    );
  }

  enter(): void {
    this.#entered = true;
    this.#based.clear();
  }

  #stale(table: string, rowId: string): boolean {
    return !this.#entered && !this.#written.has(key(table, rowId));
  }

  names(table: string, rowId: string): boolean {
    return this.#fields.has(key(table, rowId));
  }

  /** {@link Snapshot} */
  async read(table: string, rowId: string): Promise<GenericDocument | null> {
    if (!this.#stale(table, rowId)) {
      const id = this.ctx.db.normalizeId(table, rowId);
      return id === null ? null : await this.ctx.db.get(table, id);
    }
    return await this.ctx.runQuery(ROW, { table, id: rowId }, { useStaleSnapshot: true });
  }

  async overlay(table: string, row: GenericDocument): Promise<Record<string, Value>> {
    const rowId = String(row._id);
    const out: Record<string, Value> = {};
    for (const { field } of this.#fields.get(key(table, rowId)) ?? []) {
      const { value } = await this.based(table, rowId, field, row);
      if (value !== undefined) out[field] = value;
    }
    return out;
  }

  async based(table: string, rowId: string, field: string, row: GenericDocument): Promise<Based> {
    const ref = Lineage.ref(table, rowId, field);
    const held = this.#based.get(ref);
    if (held !== undefined) return await held;
    const named = this.#fields.get(key(table, rowId))?.find((entry) => entry.field === field);
    const value = fieldValue(row, field) as Value | undefined;
    const based =
      named === undefined ? Promise.resolve({ started: false, value }) : this.#view(named, value);
    this.#based.set(ref, based);
    return await based;
  }

  async #view(
    { table, rowId, field, ref, after, own, ranged }: RecordField,
    value: Value | undefined,
  ): Promise<Based> {
    const kind = this.installation.kinds.get(table)?.get(field);
    const { started, cuts, full } = await this.ctx.runQuery(
      this.installation.component.fields.view,
      { field: ref, kind, after, own: [...own] },
      this.#stale(table, rowId) ? { useStaleSnapshot: true } : {},
    );
    if (full && ranged)
      throw inadmissible("limitExceeded", `${table}.${field} holds too much to fold a range over`);
    const moved = Cuts.apply(value, cuts);
    return {
      started,
      value: moved === undefined ? undefined : await this.hosting(table, field, moved),
    };
  }
}
