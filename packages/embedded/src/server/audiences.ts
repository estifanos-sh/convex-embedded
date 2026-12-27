import type { GenericDocument, GenericQueryCtx, GenericDataModel } from "convex/server";
import { type GenericId, type Infer, v } from "convex/values";

import type { AudienceHandle } from "../component/senders";
import { Hex } from "../lib/digest";
import { hostedError } from "../lib/error";
import { Reader } from "../lib/reader";
import { Rows } from "../lib/rows";
import type { rootedValidator } from "../component/roots";
import type { Installation } from "./installation";
import type { Lineages } from "./lineage";
import type { Audience, Rooted, Stated } from "../../../../docs/spec/fields/sealed.yaml";

/** docs/spec/fields/sealed.yaml, Rooted */
export const cancelValidator = () =>
  v.object({ table: v.string(), rowId: v.string(), field: v.optional(v.string()) });
export type Cancel = Infer<ReturnType<typeof cancelValidator>>;

/** docs/spec/fields/sealed.yaml, Rooted */
export const deferralValidator = () =>
  cancelValidator().extend({
    root: v.object({
      table: v.string(),
      row: v.string(),
      refuse: v.array(v.union(v.literal("keyed"), v.literal("keyless"), v.literal("unrooted"))),
      message: v.string(),
    }),
  });
export type Deferral = Infer<ReturnType<typeof deferralValidator>>;

type Deferred = Deferral["root"];
type Reason = Infer<ReturnType<typeof rootedValidator>>;

const HANDLE = 8;

/** {@link Rooted} */
export type Taken =
  | { readonly kind: "deferred"; readonly root: Deferred }
  | { readonly kind: "admitted"; readonly table: string; readonly id: GenericId<string> };

/** docs/spec/fields/sealed.yaml, Rooted */
type Cancelled =
  | { readonly kind: "row" }
  | { readonly kind: "fields"; readonly fields: Set<string> };

/** {@link Rooted} */
export interface Named {
  born(id: string): boolean;
  written(id: string): GenericDocument | undefined;
  current(table: string, id: GenericId<string>): Promise<GenericDocument | null>;
}

/** {@link Rooted} */
export class Audiences {
  /** {@link Rooted} */
  readonly #admitted = new Map<GenericId<string>, string>();
  /** {@link Rooted} */
  readonly #deferred = {
    fields: new Rows<Map<string, Deferred>>(),
    rows: new Rows<Deferred>(),
    cancelled: new Rows<Cancelled>(),
  };
  /** {@link Rooted} */
  readonly #roots = new Rows<Reason>();

  constructor(
    private readonly installation: Installation,
    private readonly lineages: Lineages,
    private readonly db: Pick<GenericQueryCtx<GenericDataModel>["db"], "normalizeId">,
    private readonly ask: Pick<GenericQueryCtx<GenericDataModel>, "runQuery">,
    private readonly rows: Named,
  ) {}

  /** {@link Rooted} */
  async audience(
    table: string,
    id: GenericId<string> | null,
    keyless: boolean,
    message: string,
  ): Promise<Taken | undefined> {
    const refuse: Reason[] = keyless ? ["keyed", "unrooted"] : ["keyless"];
    if (
      id !== null &&
      this.installation.placements.keyed[table] !== undefined &&
      !this.rows.born(id)
    ) {
      const row = await this.lineages.lineage(table, id);
      return { kind: "deferred", root: { table, row, refuse, message } };
    }
    if ((id !== null && (await this.keyless(table, id))) !== keyless)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", message);
    return id !== null && keyless ? { kind: "admitted", table, id } : undefined;
  }

  /** {@link Audience}, {@link Stated} */
  async checks(
    table: string,
    value: Record<string, unknown>,
    current: GenericDocument | null,
  ): Promise<Map<string, Taken | undefined>> {
    const checks = new Map<string, Taken | undefined>();
    for (const sealed of this.installation.concerned(table, Object.keys(value), current, value)) {
      const named = Object.hasOwn(value, sealed.field);
      const moved = Object.hasOwn(value, sealed.audience);

      const held = named ? value[sealed.field] : current?.[sealed.field];
      if (held === undefined || held === null || held instanceof ArrayBuffer) {
        checks.set(sealed.field, undefined);
        continue;
      }
      const row = moved ? value[sealed.audience] : current?.[sealed.audience];
      const id = typeof row === "string" ? this.db.normalizeId(sealed.table, row) : null;
      const enveloped =
        Audiences.filed(sealed.validator) && typeof held === "string"
          ? (
              await this.ask.runQuery(this.installation.component.protocol.seals, {
                storageIds: [held],
              })
            ).some((seal) => seal !== "plain")
          : false;
      checks.set(
        sealed.field,
        await this.audience(
          sealed.table,
          id,
          !enveloped,
          enveloped
            ? `${table}.${sealed.field} names a sealed file in a keyless audience: only a plain file is named there.`
            : `${table}.${sealed.field} holds a plain value in a keyed audience: only a keyless audience's sealed field is plain.`,
        ),
      );
    }
    return checks;
  }

  /** {@link Stated} */
  static filed(this: void, validator: string): boolean {
    const decoded: unknown = JSON.parse(validator);
    return (
      typeof decoded === "object" &&
      decoded !== null &&
      Reflect.get(decoded, "type") === "id" &&
      Reflect.get(decoded, "tableName") === "_storage"
    );
  }

  /** {@link Audience} */
  async sender(
    { table, audience }: { readonly table: string; readonly audience: string },
    value: unknown,
    row: GenericDocument,
  ): Promise<AudienceHandle | undefined> {
    const handle = value instanceof ArrayBuffer ? Audiences.handle(value) : undefined;
    const named = row[audience];
    return handle === undefined || typeof named !== "string"
      ? undefined
      : { table, row: await this.lineages.lineage(table, named), handle };
  }

  /** An envelope's sender handle, the 8 bytes after its version and generation, each a varint
   * (docs/spec/fields/sealed.yaml, Envelope); none for a value too short to be one. */
  static handle(this: void, envelope: ArrayBuffer): string | undefined {
    const input = new Reader(new Uint8Array(envelope));
    try {
      input.u32();
      input.u32();
      return Hex.encode(input.take(HANDLE));
    } catch {
      // A value too short to spell a header and a handle names no sender.
      return undefined;
    }
  }

  /** {@link Rooted} */
  check(table: string, rowId: string, checks: ReadonlyMap<string, Taken | undefined>): void {
    for (const [field, taken] of checks) {
      if (taken?.kind === "deferred") {
        Audiences.#defer(this.#deferred, table, rowId, field, taken.root);
        continue;
      }
      this.undefer(table, rowId, field);
      if (taken !== undefined) this.#admitted.set(taken.id, taken.table);
    }
  }

  /** {@link Rooted} */
  async argued(table: string, id: GenericId<string> | null, message: string): Promise<void> {
    if (id === null || !(await this.stated(table, id)))
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", message);
    const taken = await this.audience(table, id, true, message);
    if (taken?.kind === "deferred") Audiences.#stand(this.#deferred.rows, table, id, taken.root);
    else if (taken !== undefined) this.#admitted.set(taken.id, taken.table);
  }

  /** {@link Rooted} */
  cross(): { audiences: Deferral[]; cancelled: Cancel[] } {
    const { fields, rows, cancelled } = this.#deferred;
    const crossed = {
      audiences: [
        ...[...fields.entries()].flatMap(([table, rowId, held]) =>
          [...held].map(([field, root]) => ({ table, rowId, field, root })),
        ),
        ...[...rows.entries()].map(([table, rowId, root]) => ({ table, rowId, root })),
      ],
      cancelled: [...cancelled.entries()].flatMap(([table, rowId, held]) =>
        held.kind === "row"
          ? [{ table, rowId }]
          : [...held.fields].map((field) => ({ table, rowId, field })),
      ),
    };
    fields.clear();
    rows.clear();
    cancelled.clear();
    return crossed;
  }

  /** {@link Rooted} */
  defers(deferrals: readonly Deferral[], cancels: readonly Cancel[]): void {
    for (const { table, rowId, field } of cancels) this.undefer(table, rowId, field);
    for (const { table, rowId, field, root } of deferrals)
      if (field === undefined) Audiences.#stand(this.#deferred.rows, table, rowId, root);
      else Audiences.#defer(this.#deferred, table, rowId, field, root);
  }

  /** {@link Rooted} */
  static #stand(
    this: void,
    rows: Rows<Deferred>,
    table: string,
    rowId: string,
    root: Deferred,
  ): void {
    const held = rows.get(table, rowId);
    if (held === undefined || held.refuse.every((reason) => root.refuse.includes(reason)))
      rows.set(table, rowId, root);
  }

  /** {@link Rooted} */
  static #defer(
    this: void,
    deferred: { readonly fields: Rows<Map<string, Deferred>> },
    table: string,
    rowId: string,
    field: string,
    root: Deferred,
  ): void {
    const held = deferred.fields.get(table, rowId);
    if (held === undefined) deferred.fields.set(table, rowId, new Map([[field, root]]));
    else held.set(field, root);
  }

  /** {@link Rooted} */
  undefer(table: string, rowId: string, field?: string): void {
    const { fields, cancelled } = this.#deferred;
    if (field === undefined) {
      fields.delete(table, rowId);
      cancelled.set(table, rowId, { kind: "row" });
      return;
    }
    fields.get(table, rowId)?.delete(field);
    const held = cancelled.get(table, rowId);
    if (held === undefined)
      cancelled.set(table, rowId, { kind: "fields", fields: new Set([field]) });
    else if (held.kind === "fields") held.fields.add(field);
  }

  /** {@link Rooted} */
  async keyless(table: string, id: GenericId<string>): Promise<boolean> {
    if (this.installation.placements.keyed[table] === undefined) return false;
    if (!this.rows.born(id)) {
      const row = await this.lineages.lineage(table, id);
      await this.#rooted([{ table, row }]);
      return this.#root(table, row) === "keyless";
    }
    return await this.stated(table, id, this.rows.written(id));
  }

  /** {@link Rooted} */
  async #rooted(rows: readonly { table: string; row: string }[]): Promise<void> {
    const asked = Rows.distinct(
      rows.flatMap(({ table, row }) =>
        this.#roots.has(table, row) ? [] : [{ table, rowId: row }],
      ),
    );
    if (asked.length === 0) return;
    const rooted = await this.ask.runQuery(this.installation.component.rows.rooted, {
      rows: asked.map(({ table, rowId }) => ({ table, row: rowId })),
    });
    for (const [at, { table, rowId }] of asked.entries()) {
      const root = rooted[at];
      if (root === undefined)
        throw hostedError(
          "EMBEDDED_INVARIANT",
          "rows:rooted answered fewer roots than it was asked",
        );
      this.#roots.set(table, rowId, root);
    }
  }

  /** {@link Rooted} */
  #root(table: string, row: string): Reason {
    const root = this.#roots.get(table, row);
    if (root === undefined)
      throw hostedError("EMBEDDED_INVARIANT", `the root of ${table} row ${row} went unread`);
    return root;
  }

  /** {@link Rooted} */
  async stated(table: string, id: GenericId<string>, inserted?: GenericDocument): Promise<boolean> {
    const keyed = this.installation.placements.keyed[table];
    if (keyed === undefined) return false;
    const stated = (inserted ?? (await this.rows.current(table, id)))?.[keyed.field];
    return stated !== undefined && stated !== keyed.keyed;
  }

  /** {@link Rooted} */
  get admitted(): { table: string; id: string }[] {
    return [...this.#admitted].map(([id, table]) => ({ table, id }));
  }

  /** {@link Rooted}, {@link Seated} */
  admit(rows: readonly { table: string; id: string }[]): void {
    for (const { table, id } of rows) {
      const normalized = this.db.normalizeId(table, id);
      if (normalized !== null) this.#admitted.set(normalized, table);
    }
  }

  /** {@link Rooted} */
  async rooted(): Promise<void> {
    for (const [id, table] of this.#admitted) {
      const lineage = await this.lineages.lineage(table, id);
      const message = `${table} row ${id} held plain values as keyless, and this transaction commits it keyed or deleted: only a keyless audience's sealed field is plain.`;
      if (!(await this.stated(table, id))) throw hostedError("EMBEDDED_INVALID_ARGUMENT", message);
      const root: Deferred = { table, row: lineage, refuse: ["keyed"], message };
      Audiences.#stand(this.#deferred.rows, table, id, root);
    }
  }
}
