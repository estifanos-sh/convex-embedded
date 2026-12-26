import { EmbeddedError, hostedError, hostedFailure, inadmissible } from "../lib/error";
import { Cells } from "../lib/cells";
import { Rows } from "../lib/rows";
import type { GenericId, Value as ConvexValue } from "convex/values";
import type {
  GenericDataModel,
  GenericDatabaseReader,
  GenericDatabaseWriter,
  GenericDocument,
  GenericQueryCtx,
  PaginationResult,
} from "convex/server";

import { ensureReplicatedTable } from "../schema/define";
import { fieldValue } from "../schema/field";
import { EMBEDDED, Embedded, type Placement, type Written as Placed } from "../schema/embedded";
import { root } from "../schema/disclosure";
import { Asked } from "./asked";
import { Described } from "./described";
import { ProjectedQuery } from "./hosted";
import { DocumentSize } from "../lib/size";
import { Lineages } from "./lineage";
import { Reads } from "./reads";
import { Watched, type Cell } from "./watched";
import type { Bases } from "./bases";
import type { Gone, Forwarded } from "../../../../docs/spec/sync/keys.yaml";
import type { Installation } from "./installation";
import type { Minted, Paginated, QueryRow, Ranged } from "./query";
import { Bounds } from "./bounds";
import { Ledger } from "./ledger";
import type { Change, Digests } from "./digests";
import type { Cancel, Deferral, Root, Prior } from "./batch";
import { ValueHasher } from "../lib/hash";
import { Meter } from "../component/meter";
import { UnitRow } from "../component/unitrow";
import { compare } from "../lib/compare";
import { LIMITS } from "../lib/limits";
import { record } from "../lib/record";
import { type Handed, Returned } from "../lib/returned";
import { Intact } from "./intact";
import { Walked } from "./walked";
import { Value } from "../client/value";
import { type Kind } from "../sequence/schema";
import { Veiled } from "./veiled";
import { Hex } from "../lib/digest";
import { Reader } from "../lib/reader";
import type { AudienceHandle, Enveloped } from "../component/senders";

import { Turn } from "./turn";
import { Writes } from "./writes";
import { Tally } from "./tally";
import { Cached } from "./cached";
import { Views } from "./views";
import { Lent } from "./lent";
import { reach } from "../contract/reach";
import { Minted as MintedId } from "../lib/minted";
import { TableNumber } from "../lib/table";
import type {
  Collected,
  Faithful,
  Hold,
  Hosted,
  Inserted,
  Removed,
  Rendered,
  Snapshot,
} from "../../../../docs/spec/fields/log.yaml";
import type { Absent, Accessors, Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Nested as NestedLimits } from "../../../../docs/spec/runtime/meta.yaml";
import type { Caller, Nested, Unreturned } from "../../../../docs/spec/sync/pages.yaml";
import type { Readings } from "./readings";
import type {
  Superseded as SupersededLaw,
  Unframed,
  Sourced,
} from "../../../../docs/spec/sync/peers.yaml";
import type {
  Attached,
  Audience,
  File,
  Image,
  Rooted,
  Stated,
  Unindexed,
} from "../../../../docs/spec/fields/sealed.yaml";
import type { Written } from "../../../../docs/spec/mutations/settlement.yaml";
import type { Answered } from "../../../../docs/spec/sync/push.yaml";
import type { Located } from "../../../../docs/spec/runtime/dispatch.yaml";
import type { Deployment, Owned } from "../../../../docs/spec/mutations/replay.yaml";
import type { Seated, Serial } from "../../../../docs/spec/mutations/nested.yaml";
import type { Grown, Single } from "../../../../docs/spec/queries/pagination.yaml";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Document } from "../../../../docs/spec/runtime/limits/documents.yaml";
import type { Versioned } from "../../../../docs/spec/runtime/schema.yaml";
import type { Page } from "../../../../docs/spec/runtime/limits/transactions.yaml";

/** The bytes of an envelope's sender handle (docs/spec/fields/sealed.yaml, Envelope). */
const HANDLE = 8;

export type HostedReader = GenericDatabaseReader<GenericDataModel>;
export type HostedWriter = GenericDatabaseWriter<GenericDataModel>;
export type PatchValue<T> = { [P in keyof T]?: undefined extends T[P] ? T[P] | undefined : T[P] };

/** {@link Rendered} */
type Deferred = Deferral["root"];
/** {@link Rooted} */
export type Taken =
  | { readonly kind: "deferred"; readonly root: Deferred }
  | { readonly kind: "admitted"; readonly table: string; readonly id: GenericId<string> };
/** {@link Unframed} */
export interface Celled {
  readonly fields: readonly string[];
  readonly stored: Embedded;
}

/** {@link Unreturned} */
type Held =
  | {
      readonly kind: "read";
      readonly table: string;
      readonly rowId: string;
      readonly stored: GenericDocument;
      readonly fields: GenericDocument;
      readonly ranged: Ranged | undefined;
    }
  | { readonly kind: "handed"; readonly row: QueryRow; readonly ranged: Ranged | undefined };

/** docs/spec/fields/sealed.yaml, Rooted */
type Cancelled =
  | { readonly kind: "row" }
  | { readonly kind: "fields"; readonly fields: Set<string> };

/** {@link Unreturned} */
const joined = (held: Ranged | undefined, next: Ranged | undefined): Ranged | undefined =>
  held === undefined || held === next ? next : next === undefined ? held : "both";

export class Capture implements HostedReader {
  protected readonly real: HostedReader;
  /** {@link Stated} */
  protected readonly ask: Pick<GenericQueryCtx<GenericDataModel>, "runQuery">;
  readonly ledger = new Ledger(async (table, id, field) => {
    const row = await this.known(table, id);
    return (row === null ? undefined : fieldValue(row, field)) ?? null;
  });
  /** {@link Seated} */
  protected readonly before = new Rows<Map<string, ConvexValue | undefined>>();
  /** {@link Removed} */
  readonly #keyed = new Rows<Map<string, ConvexValue | undefined>>();
  protected readonly stored = new Cells();
  /** {@link Seated} */
  protected readonly departed = new Cells();
  readonly #digests = new Cells<{ readonly value: unknown; readonly digest: string }>();
  /** {@link Capability} */
  readonly #hasher = new ValueHasher();
  /** {@link Collected}, {@link Gone} */
  readonly dropped: { table: string; rowId: string; fields: string[] }[] = [];
  private readonly nested = new Map<string, QueryRow>();
  /** {@link Hold}, {@link Written} */
  readonly #holding = new Rows<{ handed: boolean; transacted: boolean; read: boolean }>();
  readonly #members = new Map<string, Held>();
  /** {@link Written} */
  protected readonly replaced = new Rows<true>();
  /** {@link Unframed} */
  readonly #cells = new Rows<{ readonly cells: Set<string>; readonly stored: Embedded }>();
  /** {@link Unframed} */
  readonly #placements = new Map<string, { unit: Placement; units: ArrayBuffer }>();
  /** {@link Unframed} */
  #placing = false;
  readonly #enveloped = new Rows<Map<string, AudienceHandle | undefined>>();
  /** {@link Sourced} */
  #named: { held: ArrayBuffer; cells: ReadonlySet<string> } | undefined;
  /** {@link Unframed} */
  readonly #rooms = new Map<string, ArrayBuffer>();
  /** {@link SupersededLaw} */
  #watched: Watched | undefined;
  /** {@link Patch} */
  readonly #restoring = new Rows<true>();
  /** {@link Patch} */
  readonly #restores = new Cells();
  /** {@link Forwarded} */
  readonly #moved = new Rows<true>();
  /** {@link Audience} */
  readonly #priors = new Cells<Pick<Prior, "seen" | "named">>();
  /** {@link Accessors} */
  readonly #returned = new Returned();
  readonly #tops = new Map<string, ReadonlySet<string>>();
  /** {@link Unreturned} */
  readonly #objects = new WeakMap<
    object,
    {
      readonly key: string;
      readonly tops: ReadonlySet<string>;
      readonly lent: Lent;
      readonly fields: GenericDocument;
    }
  >();
  #sealed = false;
  readonly #rows = new Cached();
  /** {@link Answered} */
  protected readonly inserted = new Map<string, GenericDocument>();
  /** {@link Rooted} */
  readonly #admitted = new Map<GenericId<string>, string>();
  /** {@link Rooted} */
  protected readonly deferred = {
    fields: new Rows<Map<string, Deferred>>(),
    rows: new Rows<Deferred>(),
    cancelled: new Rows<Cancelled>(),
  };
  /** {@link Rooted} */
  readonly #roots = new Rows<Root["rooted"]>();
  readonly lineages: Lineages;
  readonly reads: Reads | undefined;
  /** {@link Caller} */
  readonly bounds: Bounds;
  minted: Minted[] = [];
  /** docs/spec/files/hosted.yaml, Rows */
  readonly asked = new Asked();
  /** {@link Single}, {@link Page}, {@link Grown} */
  paging: Paginated | undefined;
  readonly meter: Meter;
  /** {@link NestedLimits} */
  readonly tally: Tally | undefined;
  readonly turn: Turn;
  /** {@link NestedLimits} */
  readonly #points = new Rows<true>();
  constructor(
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "db" | "runQuery" | "meta">,
    readonly installation: Installation,
    protected readonly source: Bases | undefined,
    paging = false,
    bounds?: Bounds,
    readonly views?: Views,
    /** {@link Nested} */
    readonly readings?: Readings,
  ) {
    this.real = ctx.db;
    this.tally = Tally.decode(ctx);
    this.turn = new Turn(this, this.tally);
    const beside = this.tally?.beside(ctx) ?? ctx;
    this.ask = beside;
    this.meter = new Meter(ctx);
    this.bounds = bounds ?? new Bounds(ctx, installation.component.rows.page);
    this.lineages = new Lineages(beside, installation, {
      get: async (table, id) => await this.#own(table, id, () => this.row(table, id)),
    });
    this.reads = paging ? new Reads(installation.indexes) : undefined;
  }

  /** {@link NestedLimits} */
  #own<T>(table: string, id: string, read: () => Promise<T>): Promise<T> {
    return this.tally?.name(table, id, read) ?? read();
  }

  /** {@link NestedLimits} */
  protected pointed(table: string, id: string): boolean {
    return this.#points.has(table, id);
  }

  /** {@link NestedLimits} */
  protected async point(table: string, id: GenericId<string>): Promise<GenericDocument | null> {
    this.#points.set(table, id, true);
    return await this.real.get(table, id);
  }

  /** {@link Seated} */
  get owes(): boolean {
    return false;
  }

  /** {@link Seated} */
  async flush(): Promise<void> {}

  get placements(): Installation["placements"] {
    return this.installation.placements;
  }

  /** {@link Serial} */
  get system(): HostedReader["system"] {
    return new Described(this.turn.through(this.real.system), this.asked);
  }

  /** {@link Deployment} */
  protected hosts(table: string): boolean {
    ensureReplicatedTable(this.installation.replicated, table);
    return false;
  }

  /** {@link Deployment} */
  protected async unnamed(_id: GenericId<string>): Promise<GenericDocument | null> {
    return null;
  }

  holds(table: string, id: string): boolean {
    return this.lineages.takes(table, id);
  }

  /** {@link Deployment} */
  normalizeId<T extends string>(table: T, id: string): GenericId<T> | null {
    if (!table.startsWith("_")) this.hosts(table);
    return this.normalized(table, id);
  }

  /** {@link Spelled} */
  normalized<T extends string>(table: T, id: string): GenericId<T> | null {
    return this.real.normalizeId(table, id);
  }

  async get(
    ...address: [id: GenericId<string>] | [table: string, id: GenericId<string>]
  ): Promise<GenericDocument | null> {
    if (address.length === 1) {
      const [given] = address;
      // docs/spec/runtime/dispatch.yaml, Located
      if (!Capture.spelled(given)) return await this.turn.act(() => this.real.get(given));
      const [table, id] = this.lineages.address(given, this.installation.addressed);
      return table === undefined || id === undefined
        ? await this.unnamed(given)
        : await this.get(table, id);
    }
    const [table, id] = address;
    if (this.hosts(table)) return await this.turn.act(() => this.real.get(table, id));
    const [held = null] = await this.turn.act(async () => {
      this.tally?.asks(table, id);
      const joined = await this.joined(table, id);
      // docs/spec/runtime/dispatch.yaml, Located
      return joined === null &&
        MintedId.owner(id) === undefined &&
        this.normalized(table, id) === null
        ? [await this.real.get(table, id)]
        : await this.#held(table, joined);
    });
    return this.hand(table, held);
  }

  /** {@link SupersededLaw} */
  hand<R extends GenericDocument | null>(table: string, row: R): R {
    if (row !== null && this.installation.roomed(table)) this.#watched?.hand(row);
    return row;
  }

  query(table: string): ProjectedQuery | ReturnType<HostedReader["query"]> {
    if (this.hosts(table)) return this.turn.through(this.real.query(table));
    return new ProjectedQuery(this, table, { kind: "initial", inner: this.real.query(table) });
  }

  /** {@link Rooted} */
  protected async audience(
    table: string,
    id: GenericId<string> | null,
    keyless: boolean,
    message: string,
  ): Promise<Taken | undefined> {
    const refuse: Root["rooted"][] = keyless ? ["keyed", "unrooted"] : ["keyless"];
    if (
      id !== null &&
      this.installation.placements.keyed[table] !== undefined &&
      !this.ledger.inserted(id)
    ) {
      const row = await this.lineages.lineage(table, id);
      return { kind: "deferred", root: { table, row, refuse, message } };
    }
    if ((id !== null && (await this.keyless(table, id))) !== keyless)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", message);
    return id !== null && keyless ? { kind: "admitted", table, id } : undefined;
  }

  /** {@link Rooted} */
  protected check(
    table: string,
    rowId: string,
    checks: ReadonlyMap<string, Taken | undefined>,
  ): void {
    for (const [field, taken] of checks) {
      if (taken?.kind === "deferred") {
        Capture.#defer(this.deferred, table, rowId, field, taken.root);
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
    this.check(table, id, new Map([["", await this.audience(table, id, true, message)]]));
  }

  /** {@link Rooted} */
  cross(): Deferred[] {
    const deferred = this.deferrals.map(({ root }) => root);
    this.deferred.fields.clear();
    this.deferred.rows.clear();
    this.deferred.cancelled.clear();
    return deferred;
  }

  /** {@link Rooted} */
  get deferrals(): Deferral[] {
    const deferred = this.deferred;
    return [
      ...[...deferred.fields.entries()].flatMap(([table, rowId, held]) =>
        [...held].map(([field, root]) => ({ table, rowId, field, root })),
      ),
      ...[...deferred.rows.entries()].map(([table, rowId, root]) => ({ table, rowId, root })),
    ];
  }

  /** {@link Rooted} */
  get cancels(): Cancel[] {
    return [...this.deferred.cancelled.entries()].flatMap(([table, rowId, cancelled]) =>
      cancelled.kind === "row"
        ? [{ table, rowId }]
        : [...cancelled.fields].map((field) => ({ table, rowId, field })),
    );
  }

  /** {@link Rooted} */
  defers(deferrals: readonly Deferral[], cancels: readonly Cancel[]): void {
    for (const { table, rowId, field } of cancels) this.undefer(table, rowId, field);
    for (const { table, rowId, field, root } of deferrals)
      if (field === undefined) this.deferred.rows.set(table, rowId, root);
      else Capture.#defer(this.deferred, table, rowId, field, root);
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
  protected undefer(table: string, rowId: string, field?: string): void {
    const { fields, cancelled } = this.deferred;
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
    if (!this.ledger.inserted(id)) {
      const row = await this.lineages.lineage(table, id);
      await this.#rooted([{ table, row }]);
      return this.#root(table, row) === "keyless";
    }
    return await this.stated(table, id, this.inserted.get(id));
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
  #root(table: string, row: string): Root["rooted"] {
    const root = this.#roots.get(table, row);
    if (root === undefined)
      throw hostedError("EMBEDDED_INVARIANT", `the root of ${table} row ${row} went unread`);
    return root;
  }

  /** {@link Rooted} */
  async stated(table: string, id: GenericId<string>, inserted?: GenericDocument): Promise<boolean> {
    const keyed = this.installation.placements.keyed[table];
    if (keyed === undefined) return false;
    const stated = (inserted ?? (await this.#own(table, id, () => this.row(table, id))))?.[
      keyed.field
    ];
    return stated !== undefined && stated !== keyed.keyed;
  }

  /** {@link Rooted} */
  get admitted(): { table: string; id: string }[] {
    return [...this.#admitted].map(([id, table]) => ({ table, id }));
  }

  /** {@link Rooted}, {@link Seated} */
  admit(rows: readonly { table: string; id: string }[]): void {
    for (const { table, id } of rows) {
      const normalized = this.real.normalizeId(table, id);
      if (normalized !== null) this.#admitted.set(normalized, table);
    }
  }

  /** {@link Rooted} */
  async rooted(): Promise<void> {
    for (const [id, table] of this.#admitted) {
      const lineage = await this.lineages.lineage(table, id);
      const message = `${table} row ${id} held plain values as keyless, and this transaction commits it keyed or deleted: only a keyless audience's sealed field is plain.`;
      if (!(await this.stated(table, id))) throw hostedError("EMBEDDED_INVALID_ARGUMENT", message);
      this.deferred.rows.set(table, id, { table, row: lineage, refuse: ["keyed"], message });
    }
  }

  /** {@link Hold} */
  protected differs(
    table: string,
    id: string,
    current: GenericDocument | null,
    next: GenericDocument,
    written?: readonly string[],
  ): boolean {
    if (current === null || this.#rows.get(table, id)?.kind === "stood") return true;
    if (written === undefined) return !Value.equal(current, next);
    return [...written.filter((field) => field !== EMBEDDED), EMBEDDED].some(
      (field) => !Value.equal(current[field], next[field]),
    );
  }

  protected wrote(table: string, id: string, row: GenericDocument | null | undefined): void {
    this.inserted.delete(id);
    if (row === null) this.lineages.deleted(table, id);
    if (row === undefined) this.source?.forget([{ table, rowId: id }]);
    this.#rows.wrote(table, id, row);
    this.#points.set(table, id, true);
  }

  /** {@link Seated} */
  get held(): Array<{ table: string; rowId: string; field: string; value?: ConvexValue }> {
    return [...this.before.entries()].flatMap(([table, rowId, fields]) => {
      return [...fields].map(([field, value]) =>
        value === undefined ? { table, rowId, field } : { table, rowId, field, value },
      );
    });
  }

  hold(
    held: readonly { table: string; rowId: string; field: string; value?: ConvexValue }[],
  ): void {
    for (const { table, rowId, field, value } of held) {
      const fields = this.before.get(table, rowId) ?? new Map<string, ConvexValue | undefined>();
      this.before.set(table, rowId, fields);
      if (!fields.has(field)) fields.set(field, value);
    }
  }

  /** {@link Forwarded} */
  async decides(digests: Digests): Promise<void> {
    if (await this.#decided(digests))
      throw hostedError(
        "EMBEDDED_UNHELD",
        "a membership is inserted, deleted or moved only by a member's device that holds what its run reads, which signs its keyring",
      );
  }

  async #decided(digests: Digests): Promise<boolean> {
    const { memberships } = this.installation;
    for (const { table, id, inserted, deleted } of this.ledger.rows()) {
      if (!memberships.has(table) || !(inserted || deleted || this.#moved.has(table, id))) continue;
      const known = this.inserted.get(id) ?? (await this.known(table, id));
      if (known === null && inserted) continue;
      const current = known === null ? null : Capture.bare(known);
      const { pairs } = Embedded.decode(known);
      if (!digests.holds(this.installation, table, id, current, pairs)) return true;
    }
    return false;
  }

  /** {@link Forwarded} */
  protected move(
    table: string,
    id: string,
    current: GenericDocument | null,
    next: GenericDocument,
    { fields }: Celled,
    replaced: boolean,
  ): void {
    if (current === null) return;
    this.#prior(table, id, current, next, (field) => replaced || fields.includes(field));
    const readers = this.installation.memberships.get(table);
    if (readers === undefined) return;
    if ([readers.field, readers.audience].some((field) => !Object.is(current[field], next[field])))
      this.#moved.set(table, id, true);
  }

  /** {@link Stated} */
  protected static filed(this: void, validator: string): boolean {
    const decoded: unknown = JSON.parse(validator);
    return (
      typeof decoded === "object" &&
      decoded !== null &&
      Reflect.get(decoded, "type") === "id" &&
      Reflect.get(decoded, "tableName") === "_storage"
    );
  }

  /** {@link Audience}, {@link File} */
  async attached(): Promise<void> {
    for (const { table, rowId, field, named } of this.priors) {
      const held = named?.held;
      const declared = this.installation.sealed.get(table)?.get(field);
      if (held === undefined || declared === undefined || !Capture.filed(declared.validator))
        continue;
      const row = await this.known(table, rowId);
      const to = row?.[declared.audience];
      if (typeof to !== "string" || to === held.audience) continue;
      if (this.#hasher.digest(row?.[field]) !== held.digest) continue;
      if (await this.#plain(declared.table, to)) continue;
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `${table}.${field} of ${rowId} names a file sealed to the audience the row leaves: name one sealed to the audience it enters.`,
      );
    }
    await this.#fitted();
  }

  /** {@link Attached} */
  async #fitted(): Promise<void> {
    const files: { storageId: string; table: string; row: string }[] = [];
    const places: string[] = [];
    for (const { table, rowId, field } of await this.enveloped()) {
      const declared = this.installation.sealed.get(table)?.get(field);
      if (declared === undefined || !Capture.filed(declared.validator)) continue;
      const row = await this.known(table, rowId);
      const storageId = row?.[field];
      const audience = row?.[declared.audience];
      if (typeof storageId !== "string" || typeof audience !== "string") continue;
      const id = this.normalized(declared.table, audience);
      if (id === null) continue;
      files.push({
        storageId,
        table: declared.table,
        row: await this.lineages.lineage(declared.table, id),
      });
      places.push(`${table}.${field} of ${rowId}`);
    }
    if (files.length === 0) return;
    const roomed = await this.ask.runQuery(this.installation.component.protocol.roomed, { files });
    const at = roomed.indexOf(false);
    if (at >= 0)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `${places[at]} names a file sealed to another audience than the row's: name one sealed to it.`,
      );
  }

  /** {@link Audience} */
  #prior(
    table: string,
    id: string,
    current: GenericDocument,
    next: GenericDocument,
    names: (field: string) => boolean,
  ): void {
    for (const { field, audience, validator } of this.installation.sealed.get(table)?.values() ??
      []) {
      const from = current[audience];
      const value = current[field];
      const named = names(audience);
      if (!named && Object.is(from, next[audience]) && Value.equal(value, next[field])) continue;
      const bytes =
        typeof value === "string" ? Capture.filed(validator) : value instanceof ArrayBuffer;
      const observed =
        typeof from === "string" && bytes
          ? { held: { audience: from, digest: this.#hasher.digest(value) } }
          : {};
      this.precede([
        { table, rowId: id, field, seen: observed, ...(named ? { named: observed } : {}) },
      ]);
    }
  }

  /** {@link Audience} */
  get priors(): Prior[] {
    return [...this.#priors.entries()].map(([table, rowId, field, held]) => ({
      table,
      rowId,
      field,
      ...held,
    }));
  }

  /** {@link Audience} */
  precede(priors: readonly Prior[]): void {
    for (const { table, rowId, field, ...prior } of priors)
      this.#priors.set(table, rowId, field, { ...prior, ...this.#priors.get(table, rowId, field) });
  }

  /** {@link Seated} */
  leave(heads: readonly { table: string; rowId: string; name: string }[]): void {
    for (const { table, rowId, name } of heads) {
      const held = this.before.get(table, rowId);
      const current = this.#rows.value(table, rowId);
      if (
        this.ledger.inserted(rowId) ||
        this.stored.has(table, rowId, name) ||
        held === undefined ||
        current === undefined ||
        current === null
      )
        continue;
      const before = held.get(name);
      if (before === undefined || current[name] === undefined) continue;
      this.departed.add(table, rowId, name);
    }
  }

  digest(table: string, rowId: string, name: string, value: unknown): string {
    const held = this.#digests.get(table, rowId, name);
    if (held !== undefined && held.value === value) return held.digest;
    const hashed = this.#hasher.digest(value);
    this.#digests.set(table, rowId, name, { value, digest: hashed });
    return hashed;
  }

  /** {@link Snapshot} */
  async again(rows: readonly { table: string; rowId: string }[]): Promise<void> {
    for (const { table, rowId } of rows) {
      const id = this.real.normalizeId(table, rowId);
      if (id === null) this.#rows.read(table, rowId, null);
      else await this.row(table, id);
    }
  }

  /** {@link Patch} */
  restore(table: string, rowId: string): void {
    this.#restoring.set(table, rowId, true);
  }

  /** {@link Patch} */
  restored(table: string, rowId: string, name: string): boolean {
    return this.#restores.has(table, rowId, name);
  }

  /** {@link Patch} */
  get restores(): Array<{ table: string; rowId: string; field: string }> {
    return [...this.#restores.entries()].map(([table, rowId, field]) => ({ table, rowId, field }));
  }

  /** {@link Patch} */
  took(
    fields: readonly { table: string; rowId: string; field: string }[],
    restored: readonly { table: string; rowId: string; field: string }[],
  ): void {
    for (const { table, rowId, field } of fields) this.#restores.delete(table, rowId, field);
    for (const { table, rowId, field } of restored) this.#restores.add(table, rowId, field);
  }

  /** {@link Hold} */
  #hold(table: string, rowId: string): { handed: boolean; transacted: boolean; read: boolean } {
    const held = this.#holding.get(table, rowId);
    if (held !== undefined) return held;
    const fresh = { handed: false, transacted: false, read: false };
    this.#holding.set(table, rowId, fresh);
    return fresh;
  }

  /** {@link Hold} */
  handed(table: string, rowId: string): boolean {
    return this.#holding.get(table, rowId)?.handed === true;
  }

  /** {@link Hold} */
  transacted(table: string, rowId: string): boolean {
    return (
      this.#holding.get(table, rowId)?.transacted === true ||
      this.before.has(table, rowId) ||
      this.ledger.plain(rowId)
    );
  }

  async paginated(
    read: () => Promise<PaginationResult<GenericDocument>>,
  ): Promise<PaginationResult<GenericDocument>> {
    this.#single();
    const page = await read();
    let bytesRead = 0;
    for (const row of page.page) bytesRead += DocumentSize.value(row);
    this.carry({ usage: { documentsRead: page.page.length, bytesRead, databaseQueries: 1 } });
    return page;
  }

  /** {@link Single} */
  carry(paging: Paginated): void {
    this.#single();
    this.paging = paging;
  }

  /** {@link Single} */
  #single(): void {
    if (this.paging !== undefined)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "This query function ran multiple paginated queries. Convex only supports a single paginated query in each query function.",
      );
  }

  async known(table: string, id: string): Promise<GenericDocument | null> {
    const held = this.#rows.value(table, id);
    if (held !== undefined) return held;
    const found = this.real.normalizeId(table, id);
    return found === null ? null : this.row(table, found);
  }

  /** {@link Patch} */
  async frame(
    pushed: readonly {
      readonly table: string;
      readonly rowId: string;
      readonly field: string;
      readonly hosted: string;
    }[],
  ): Promise<void> {
    if (this.source === undefined || pushed.length === 0) return;
    const asked = [];
    for (const { hosted, ...field } of pushed)
      asked.push({ pushed: field, row: await this.base(field.table, hosted) });
    await this.source.frame(asked);
  }

  /** {@link Faithful}, {@link Patch} */
  async faithful(
    pushed: { readonly table: string; readonly rowId: string; readonly field: string },
    rowId: string,
    expected: ConvexValue | undefined,
    restored = false,
  ): Promise<boolean> {
    if (this.source === undefined) return true;
    const row = await this.base(pushed.table, rowId);
    return await this.source.faithful(pushed, rowId, row, expected, restored);
  }

  protected unkeyed(
    table: string,
    id: string,
    current: GenericDocument | null,
    presence: ReadonlyMap<string, unknown>,
  ): void {
    if (current === null || presence.size === 0) return;
    const held = this.#keyed.get(table, id) ?? new Map<string, ConvexValue | undefined>();
    this.#keyed.set(table, id, held);
    for (const field of presence.keys())
      if (!held.has(field)) held.set(field, fieldValue(current, field));
  }

  /** {@link Removed} */
  async found(table: string, id: string): Promise<GenericDocument | null> {
    const row = await this.base(table, id);
    const moved = this.#keyed.get(table, id);
    if (row === null || moved === undefined) return row;
    const seated = this.before.get(table, id);
    const out: GenericDocument = { ...row };
    for (const [field, value] of moved)
      if (seated?.has(field) !== true) assignField(out, field, value ?? DELETE_FIELD);
    return out;
  }

  /** {@link Seated} */
  async base(table: string, id: string): Promise<GenericDocument | null> {
    const row = await this.known(table, id);
    const held = this.before.get(table, id);
    if (row === null) return row;
    if (held === undefined) return row;
    const based: GenericDocument = { ...row };
    for (const [field, value] of held) assignField(based, field, value ?? DELETE_FIELD);
    return based;
  }

  async visible(table: string, id: string): Promise<GenericDocument | null> {
    await this.#own(table, id, () => this.known(table, id));
    await this.#stamp(table, id);
    const [held = null] = await this.#held(table, this.#rows.value(table, id) ?? null);
    return held;
  }

  /** {@link Owned} */
  async row(table: string, id: GenericId<string>): Promise<GenericDocument | null> {
    const cached = this.#rows.value(table, id);
    if (cached !== undefined) return cached;
    const written = this.ledger.inserted(id) ? this.inserted.get(id) : undefined;
    if (written !== undefined) {
      // docs/spec/fields/log.yaml, Inserted
      const current: GenericDocument = { ...written, _id: id, _creationTime: 0 };
      this.#rows.inserted(table, id, current);
      this.#hold(table, id).transacted = true;
      this.lineages.learn(table, id);
      return current;
    }
    const snapped = this.ledger.inserted(id) ? undefined : await this.source?.read(table, id);
    const current = snapped === undefined ? await this.point(table, id) : snapped;
    if (snapped === undefined) {
      this.#hold(table, id).transacted = true;
      this.#rows.read(table, id, current);
    } else this.#rows.stood(table, id, current);
    if (current !== null) this.lineages.learn(table, id);
    return current;
  }

  /** {@link Inserted} */
  async #stamp(table: string, id: string): Promise<void> {
    const read = this.#rows.ask(table, id, async () => {
      const found = this.real.normalizeId(table, id);
      return found === null ? null : await this.point(table, found);
    });
    if (read === undefined) return;
    let stored: GenericDocument | null;
    try {
      stored = await read;
    } catch (error) {
      this.#rows.answered(table, id, read, undefined);
      throw error;
    }
    this.#rows.answered(table, id, read, stored);
  }

  /** {@link Hold} */
  protected async joined(table: string, id: GenericId<string>): Promise<GenericDocument | null> {
    if (!this.#rows.has(table, id) && this.ledger.inserted(id)) await this.row(table, id);
    await this.#stamp(table, id);
    const entry = this.#rows.get(table, id);
    if (entry !== undefined && entry.kind !== "stood" && this.#points.has(table, id))
      return this.#rows.value(table, id) ?? null;
    const current = await this.point(table, id);
    this.source?.learn(table, id, current);
    this.#hold(table, id).transacted = true;
    this.#rows.read(table, id, current);
    if (current !== null) this.lineages.learn(table, id);
    return current;
  }

  async #held(table: string, row: GenericDocument | null): Promise<GenericDocument[]> {
    return row === null ? [] : await this.projected(table, [row], undefined, []);
  }

  async projectRows(
    table: string,
    values: GenericDocument[],
    met: readonly string[] = [],
    ranged: Exclude<Ranged, "both"> = "scan",
  ): Promise<GenericDocument[]> {
    return await this.projected(table, values, ranged, met);
  }

  /** {@link Unreturned} */
  async repeated(table: string, values: GenericDocument[]): Promise<void> {
    if (this.reads !== undefined) await this.projected(table, values, "scan", []);
  }

  indexed(table: string, index: string): readonly string[] {
    return this.installation.indexes.get(table)?.get(index) ?? [];
  }

  /** {@link Snapshot}, {@link Absent} */
  protected async projected(
    table: string,
    values: GenericDocument[],
    ranged: Ranged | undefined,
    met: readonly string[],
  ): Promise<GenericDocument[]> {
    const declared = this.installation.mergeFields.get(table);
    const watched = (row: GenericDocument): GenericDocument => {
      if (!this.installation.roomed(table)) return row;
      return this.#watch(table, typeof row._id === "string" ? row._id : "", row, met);
    };
    if (declared === undefined && this.reads === undefined)
      return values.map((value) =>
        watched(
          ranged === undefined
            ? new Lent(undefined, table, value, new Map(), value).row
            : Capture.bare(value),
        ),
      );
    const out: GenericDocument[] = [];
    for (const value of values) {
      const { rowId, row: laid, viewing } = await this.overlaid(table, value, declared);
      const row = laid === value && this.views !== undefined ? { ...value } : laid;
      this.#view(row, table, value, viewing);
      const fields = Capture.bare(row);
      this.#members.set(rowId, {
        kind: "read",
        table,
        rowId,
        stored: row,
        fields,
        ranged: joined(this.#members.get(rowId)?.ranged, ranged),
      });
      /** {@link Owned} */
      out.push(watched(this.#lent(table, rowId, declared, fields)));
    }
    return out;
  }

  /** {@link Snapshot} */
  protected async overlaid(
    table: string,
    value: GenericDocument,
    declared: ReadonlyMap<string, unknown> | undefined,
  ): Promise<{ rowId: string; row: GenericDocument; viewing: ReadonlyMap<string, Kind> }> {
    const rowId = typeof value._id === "string" ? value._id : "";
    this.lineages.learn(table, rowId);
    let row = value;
    const held =
      declared === undefined || this.views === undefined
        ? new Map<string, Kind>()
        : this.views.held(table);
    if (declared === undefined) return { rowId, row, viewing: held };
    for (const [field, overlay] of Object.entries(
      (await this.source?.overlay(table, value)) ?? {},
    )) {
      if (row === value) row = { ...value };
      assignField(row, field, overlay ?? DELETE_FIELD);
    }
    let unwritten: Map<string, Kind> | undefined;
    for (const [field, written] of this.ledger.written(table, rowId)) {
      if (held.has(field)) (unwritten ??= new Map(held)).delete(field);
      if (row === value) row = { ...value };
      assignField(row, field, written === null ? DELETE_FIELD : written);
    }
    return { rowId, row, viewing: unwritten ?? held };
  }

  /** {@link Hold}, {@link SupersededLaw} */
  protected entered(
    table: string,
    stored: GenericDocument,
    {
      rowId,
      row,
      viewing,
    }: { rowId: string; row: GenericDocument; viewing: ReadonlyMap<string, Kind> },
    queried: boolean,
    met: readonly string[],
  ): GenericDocument {
    const held = this.#hold(table, rowId);
    held.handed = true;
    held.read = true;
    if (queried) held.transacted = true;
    const entry = this.#rows.get(table, rowId);
    if (queried && (entry === undefined || entry.kind === "stood")) {
      this.source?.learn(table, rowId, stored);
      this.#rows.read(table, rowId, stored);
    } else if (queried) this.#rows.stamped(table, rowId, stored);
    const handed = new Lent(this.views, table, stored, viewing, row).row;
    return this.installation.roomed(table) ? this.#watch(table, rowId, handed, met) : handed;
  }

  /** {@link Hosted} */
  #view(
    handed: GenericDocument,
    table: string,
    stored: GenericDocument,
    viewing: ReadonlyMap<string, Kind>,
  ): void {
    const views = this.views;
    if (views === undefined) return;
    const embedded = Embedded.decode(stored);
    for (const [name, kind] of viewing)
      if (Views.viewed(stored, embedded, name))
        Object.defineProperty(handed, name, {
          get() {
            const read = Value.clone(views.read(table, stored, name, kind));
            assignField(handed, name, read);
            return read;
          },
          set(written: unknown) {
            assignField(handed, name, written);
          },
          enumerable: true,
          configurable: true,
        });
  }

  /** {@link Located} */
  protected static spelled(this: void, id: string): boolean {
    return MintedId.owner(id) !== undefined || TableNumber.decode(id) !== undefined;
  }

  /** {@link Removed} */
  protected static present(
    this: void,
    table: string,
    field: string,
    held: unknown,
    optional: boolean,
  ): void {
    if (held === null || (held === undefined && !optional))
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        reach(held === null ? "nulled" : "required", `${table}.${field}`),
      );
  }

  /** {@link Unindexed} */
  protected static veils(
    this: void,
    value: Record<string, unknown>,
    current: Record<string, unknown> | null,
    field: string,
  ): boolean {
    const written = value[field] === undefined ? current?.[field] : value[field];
    return Veiled.decode(written) !== undefined;
  }

  /** {@link Versioned} */
  protected static bare(this: void, row: GenericDocument): GenericDocument {
    if (!Object.hasOwn(row, EMBEDDED)) return row;
    const { [EMBEDDED]: _held, ...rest } = row;
    return rest;
  }

  add(rows: QueryRow[]): void {
    for (const row of rows) {
      this.#hold(row.table, row.rowId).handed = true;
      const held = this.#members.get(row.rowId);
      const ranged = joined(held?.ranged, row.ranged);
      this.#members.set(
        row.rowId,
        held === undefined ? { kind: "handed", row, ranged } : { ...held, ranged },
      );
      this.nested.set(row.rowId, row);
      for (const { field } of row.merged) this.#note(row.rowId, root(field));
    }
  }

  /** {@link Unframed} */
  get cells(): Rows<{ readonly cells: ReadonlySet<string> }> {
    return this.#cells;
  }

  /** docs/spec/sync/keys.yaml, Withheld; docs/spec/fields/sealed.yaml, Audience */
  async senders(): Promise<AudienceHandle[]> {
    const handles = new Map<string, AudienceHandle>();
    for (const { sealed } of await this.enveloped())
      if (sealed !== undefined)
        handles.set(`${sealed.table}\u0000${sealed.row}\u0000${sealed.handle}`, sealed);
    return [...handles.values()];
  }

  /** docs/spec/sync/keys.yaml, Withheld; docs/spec/mutations/nested.yaml, Seated */
  async enveloped(): Promise<Enveloped[]> {
    for (const [table, rowId, fields] of this.#enveloped.entries()) {
      if ([...fields.keys()].some((field) => this.#found(table, rowId, field) !== undefined))
        await this.known(table, rowId);
      await this.#envelops(table, rowId);
    }
    return [...this.#enveloped.entries()].flatMap(([table, rowId, fields]) =>
      [...fields].map(([field, sealed]) => ({
        table,
        rowId,
        field,
        ...(sealed === undefined ? {} : { sealed }),
      })),
    );
  }

  /** docs/spec/mutations/nested.yaml, Seated */
  async joins(
    rows: readonly { table: string; rowId: string; deleted?: boolean }[],
    enveloped: readonly Enveloped[],
  ): Promise<void> {
    for (const { table, rowId, deleted } of rows)
      if (deleted === true) this.#enveloped.delete(table, rowId);
      else await this.#envelops(table, rowId);
    for (const { table, rowId, field, sealed } of enveloped)
      this.#envelopes(table, rowId).set(field, sealed);
  }

  /** docs/spec/fields/sealed.yaml, Audience */
  async #envelops(table: string, rowId: string): Promise<void> {
    const declared = this.installation.sealed.get(table);
    const fields = this.#enveloped.get(table, rowId);
    if (declared === undefined || fields === undefined) return;
    if (this.#rows.value(table, rowId) === null) return this.#enveloped.delete(table, rowId);
    const left = this.left(table, rowId);
    if (left === undefined) return;
    for (const { field, table: audiences, audience } of declared.values()) {
      if (!fields.has(field)) continue;
      const value = left[field];
      const row = left[audience];
      const found = this.#found(table, rowId, field);
      if (
        found !== undefined &&
        found.audience === row &&
        found.digest === this.#hasher.digest(value)
      ) {
        fields.delete(field);
        continue;
      }
      const handle = value instanceof ArrayBuffer ? Capture.handle(value) : undefined;
      fields.set(
        field,
        handle === undefined || typeof row !== "string"
          ? undefined
          : { table: audiences, row: await this.lineages.lineage(audiences, row), handle },
      );
    }
  }

  /** docs/spec/sync/keys.yaml, Resealed */
  #found(table: string, rowId: string, field: string): NonNullable<Prior["seen"]>["held"] {
    return this.ledger.inserted(rowId)
      ? undefined
      : this.#priors.get(table, rowId, field)?.seen?.held;
  }

  /** {@link Audience} */
  protected envelop(
    table: string,
    rowId: string,
    current: GenericDocument | null,
    next: GenericDocument,
    { fields }: Celled,
  ): void {
    for (const { field, audience } of this.installation.sealed.get(table)?.values() ?? []) {
      if (!fields.includes(field) && !fields.includes(audience)) continue;
      if (
        current !== null &&
        Object.is(current[audience], next[audience]) &&
        Value.equal(current[field], next[field])
      )
        continue;
      const held = this.#envelopes(table, rowId);
      if (!held.has(field)) held.set(field, undefined);
    }
  }

  /** {@link Image} */
  seals(table: string, rowId: string, field: string): boolean {
    return this.#enveloped.get(table, rowId)?.has(field) === true;
  }

  /** {@link Image} */
  async keylessly(table: string, field: string, row: GenericDocument): Promise<boolean> {
    const declared = this.installation.sealed.get(table)?.get(field);
    const audience = declared && row[declared.audience];
    if (declared === undefined || typeof audience !== "string") return false;
    return await this.#plain(declared.table, audience);
  }

  /** {@link Audience} */
  async #plain(table: string, audience: string): Promise<boolean> {
    const id = this.normalized(table, audience);
    return id !== null && (await this.keyless(table, id));
  }

  /** {@link Image} */
  moved(table: string, rowId: string, field: string): boolean {
    const audience = this.installation.sealed.get(table)?.get(field)?.audience;
    const moving = this.#priors.get(table, rowId, field)?.named?.held;
    const row = this.left(table, rowId);
    return (
      audience !== undefined &&
      moving !== undefined &&
      row?.[audience] !== moving.audience &&
      this.#hasher.digest(row?.[field]) === moving.digest
    );
  }

  #envelopes(table: string, rowId: string): Map<string, AudienceHandle | undefined> {
    let held = this.#enveloped.get(table, rowId);
    if (held === undefined)
      this.#enveloped.set(table, rowId, (held = new Map<string, AudienceHandle | undefined>()));
    return held;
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

  /** {@link Unframed} */
  place(): void {
    this.#placing = true;
  }

  /** {@link Unframed} */
  get placed(): Placed[] {
    if (!this.#placing) return [];
    return [...this.#cells.entries()].flatMap(([table, rowId, { stored }]) => {
      if (!this.ledger.inserted(rowId)) return [];
      const row = this.left(table, rowId);
      const placed = this.#unit(table, rowId, row, Embedded.decode(row), { fields: [], stored });
      return placed === undefined ? [] : [{ table, rowId, ...placed.unit }];
    });
  }

  /** {@link Unframed} */
  protected placement(
    table: string,
    id: string,
    row: GenericDocument,
    embedded: Embedded,
    written: Celled,
  ): ConvexValue | undefined {
    const placed = this.#unit(table, id, row, embedded, written);
    if (placed === undefined) return undefined;
    const { unit, units } = placed;
    return (
      (written.stored.held === embedded.held
        ? embedded.housed(units, unit.room ?? embedded.room)
        : embedded.placing([unit])
      ).value ?? {}
    );
  }

  /** {@link Sourced} */
  #sourced(stored: Embedded): ReadonlySet<string> {
    const { held } = stored;
    if (held === undefined) return new Set();
    const last = this.#named;
    if (last !== undefined && Capture.#same(last.held, held)) return last.cells;
    const cells = Embedded.cells(stored.named);
    this.#named = { held, cells };
    return cells;
  }

  /** {@link Unframed} */
  static #same(this: void, left: ArrayBuffer | undefined, right: ArrayBuffer | undefined): boolean {
    if (left === right) return true;
    if (left === undefined || right === undefined || left.byteLength !== right.byteLength)
      return false;
    const a = new Uint8Array(left);
    const b = new Uint8Array(right);
    for (let at = 0; at < a.length; at++) if (a[at] !== b[at]) return false;
    return true;
  }

  /** {@link Unframed} */
  static #spelled(this: void, bytes: ArrayBuffer | undefined): string {
    if (bytes === undefined) return "";
    const all = new Uint8Array(bytes);
    let spelled = `${all.length}:`;
    for (let at = 0; at < all.length; at += 8192) {
      const units: number[] = [];
      for (let index = at; index < Math.min(all.length, at + 8192); index += 2)
        units.push(((all[index] ?? 0) << 8) | (all[index + 1] ?? 0));
      spelled += String.fromCharCode(...units);
    }
    return spelled;
  }

  /** {@link Unframed} */
  #roomed(room: string): ArrayBuffer {
    let digest = this.#rooms.get(room);
    if (digest === undefined) this.#rooms.set(room, (digest = UnitRow.room(room)));
    return digest;
  }

  /** {@link Inline} */
  #stands(table: string, rowId: string, row: GenericDocument, embedded: Embedded): boolean {
    if (this.installation.audiences[table] === undefined) return true;
    const room = this.installation.room(table, rowId, row, embedded);
    return typeof room === "string" && Capture.#same(this.#roomed(room), embedded.room);
  }

  /** {@link Unframed} */
  #unit(
    table: string,
    rowId: string,
    row: GenericDocument | undefined,
    now: Embedded,
    written: Celled,
  ): { unit: Placement; units: ArrayBuffer } | undefined {
    if (!this.#placing || row === undefined || !this.installation.roomed(table)) return undefined;
    const { fields, stored } = written;
    const all = new Set(this.#cells.get(table, rowId)?.cells);
    for (const field of fields) all.add(field);
    if (all.size === 0) return undefined;
    const steady = stored.room !== undefined && this.installation.audiences[table] === undefined;
    const digested = (): { room: unknown; digest: ArrayBuffer | undefined } => {
      const room = this.installation.room(table, rowId, row, now);
      return { room, digest: typeof room === "string" ? this.#roomed(room) : undefined };
    };
    let held = steady ? undefined : digested();
    const moves = held?.digest !== undefined && !Capture.#same(held.digest, stored.room);
    const cells: string[] = [];
    if (moves) cells.push(...all);
    else {
      const sourced = this.#sourced(stored);
      for (const cell of all) if (!sourced.has(cell)) cells.push(cell);
    }
    cells.sort(compare);
    if (cells.length === 0) {
      if (Capture.#same(now.held, stored.held) && Capture.#same(now.room, stored.room))
        return undefined;
      const plain = stored.units.find(({ unit }) => unit === "");
      if (plain === undefined || stored.held === undefined) return undefined;
      return {
        unit: { unit: plain, ...(stored.room === undefined ? {} : { room: stored.room }) },
        units: stored.held,
      };
    }
    const { room, digest } = (held ??= digested());
    const key = [
      Capture.#spelled(stored.held),
      Capture.#spelled(stored.room),
      typeof room === "string" ? room : "",
      ...cells,
    ].join("\u0000");
    let placed = this.#placements.get(key);
    if (placed === undefined) {
      const unit = new UnitRow({
        unit: "",
        ...(digest === undefined ? {} : { room: digest }),
      }).unit(stored.units.find(({ unit }) => unit === "") ?? null, stored.room, [{}], cells);
      const units = stored.placing([unit]).held;
      if (units === undefined)
        throw hostedError("EMBEDDED_INVARIANT", "a placed unit encodes no units");
      placed = { unit, units };
      this.#placements.set(key, placed);
    }
    return placed;
  }

  /** {@link Unframed} */
  left(table: string, id: string): GenericDocument | undefined {
    return this.#rows.value(table, id) ?? this.inserted.get(id) ?? undefined;
  }

  /** {@link SupersededLaw} */
  watch(): void {
    this.#watched ??= new Watched();
  }

  /** {@link SupersededLaw} */
  get watching(): boolean {
    return this.#watched !== undefined;
  }

  /** {@link SupersededLaw} */
  get fields(): Cells {
    return this.#watched?.fields ?? new Cells();
  }

  /** {@link SupersededLaw} */
  watched(read: readonly Cell[]): void {
    this.#watched?.add(read);
  }

  /** {@link SupersededLaw} */
  #watch(
    table: string,
    rowId: string,
    row: GenericDocument,
    met: readonly string[],
  ): GenericDocument {
    const watched = this.#watched;
    if (watched === undefined) return row;
    for (const field of met) watched.field(table, rowId, root(field));
    return watched.row(table, rowId, row);
  }

  /** {@link Unframed} */
  protected celled(table: string, id: string, fields: readonly string[], stored: Embedded): Celled {
    return {
      fields: fields.filter((field) => !field.startsWith("_")),
      stored: this.#cells.get(table, id)?.stored ?? stored,
    };
  }

  /** {@link Unframed} */
  protected cell(table: string, id: string, { fields, stored }: Celled): void {
    const held = this.#cells.get(table, id) ?? { cells: new Set<string>(), stored };
    for (const field of fields) held.cells.add(field);
    this.#cells.set(table, id, held);
  }

  /** {@link Accessors} */
  #lent(
    table: string,
    key: string,
    declared: ReadonlyMap<string, unknown> | undefined,
    fields: GenericDocument,
  ): GenericDocument {
    if (this.#sealed) return new Lent(undefined, table, fields, new Map(), fields).row;
    let tops = this.#tops.get(table);
    if (tops === undefined)
      this.#tops.set(table, (tops = new Set([...(declared?.keys() ?? [])].map(root))));
    const noted = { tops, note: (top: string) => this.#note(key, top) };
    const lent = new Lent(
      undefined,
      table,
      fields,
      new Map(),
      fields,
      declared === undefined ? undefined : noted,
    );
    this.#objects.set(lent.row, { key, tops, lent, fields });
    return lent.row;
  }

  #note(key: string, top: string): void {
    if (!this.#sealed) this.#returned.read(key, top);
  }

  /** {@link Wrote} */
  answer(result: unknown, page: boolean): Walked {
    this.#sealed = true;
    return new Walked(result, this.#returned, (row) => {
      const tracked = this.#objects.get(row);
      if (tracked === undefined) return undefined;
      const { key, tops, lent, fields } = tracked;
      const held = page ? this.#members.get(key) : undefined;
      return {
        name: key,
        tops,
        lent,
        intact:
          held?.kind === "read" && held.fields === fields
            ? new Intact(held.table, key, fields)
            : undefined,
      };
    });
  }

  /** {@link Accessors}, {@link Capability} */
  crossing(result: unknown): QueryRow[] {
    this.#seal();
    return Array.from(this.#members, ([key, held]) => this.#crossed(key, held, result));
  }

  /** {@link Unreturned} */
  sent({ value, intact }: Walked): { rows: QueryRow[]; withheld: Ranged | undefined } {
    this.#seal();
    const unsettled: (Handed & { readonly key: string })[] = [];
    for (const [key, held] of this.#members)
      if (!intact.has(key)) unsettled.push(this.#matched(key, held));
    const matched = new Set<string>();
    for (const { key } of this.#returned.returned(value, unsettled)) matched.add(key);
    const rows: QueryRow[] = [];
    let withheld: Ranged | undefined;
    for (const [key, held] of this.#members)
      if (intact.has(key) || matched.has(key)) rows.push(this.#crossed(key, held, value));
      else withheld = joined(withheld, held.ranged);
    return { rows, withheld };
  }

  #seal(): void {
    this.#sealed = true;
    this.#watched?.seal();
  }

  /** {@link Unreturned}, {@link Capability} */
  #crossed(key: string, held: Held, result: unknown): QueryRow {
    const { ranged } = held;
    if (held.kind === "handed") {
      const { row } = held;
      const split =
        result === undefined || this.nested.get(key) === row
          ? undefined
          : this.#lazy(
              key,
              row.merged.map(({ field }) => field),
              row.fields,
            );
      const crossed =
        split === undefined
          ? row
          : {
              ...row,
              fields: split.kept,
              merged: row.merged.filter(({ field }) => !split.lazy.includes(field)),
              lazy: split.lazy,
            };
      return ranged === undefined ? crossed : { ...crossed, ranged };
    }
    const { table, rowId, stored, fields } = held;
    const merged = this.#merged(table, fields);
    const split = result === undefined ? undefined : this.#lazy(key, merged, fields);
    const row: QueryRow = {
      table,
      rowId,
      fields: split?.kept ?? fields,
      merged: (split === undefined
        ? merged
        : merged.filter((field) => !split.lazy.includes(field))
      ).map((field) => ({ field, digest: this.#hasher.digest(fieldValue(fields, field)) })),
    };
    if (split !== undefined) row.lazy = split.lazy;
    if (ranged !== undefined) row.ranged = ranged;
    const embedded = Embedded.decode(stored);
    const versions = embedded.shown;
    if (versions !== undefined) row.embedded = versions;
    const units = embedded.held;
    if (units !== undefined && this.#stands(table, rowId, fields, embedded)) row.units = units;
    return Object.assign(
      row,
      Embedded.inline({
        lineage: embedded.lineage,
        refs: this.installation.refs(table, fields, embedded.pairs).packed.bytes,
      }),
    );
  }

  /** {@link Capability} */
  #merged(table: string, fields: GenericDocument): string[] {
    const declared = this.installation.mergeFields.get(table);
    if (declared === undefined) return [];
    return [...declared.keys()].filter(
      (field) =>
        fieldValue(fields, field) !== undefined && Veiled.decode(fields[field]) === undefined,
    );
  }

  /** {@link Accessors} */
  #lazy(
    key: string,
    merged: readonly string[],
    fields: GenericDocument,
  ): { lazy: string[]; kept: GenericDocument } | undefined {
    const lazy = merged.filter(
      (field) => !this.#returned.has(key, root(field)) && fieldValue(fields, field) !== undefined,
    );
    if (lazy.length === 0) return undefined;
    const kept: GenericDocument = { ...fields };
    for (const top of new Set(lazy.map(root))) delete kept[top];
    return { lazy, kept };
  }

  /** {@link Unreturned} */
  #matched(key: string, held: Held): Handed & { readonly key: string } {
    if (held.kind === "read")
      return {
        key,
        name: held.rowId,
        fields: record(held.fields),
        merged: this.#merged(held.table, held.fields).map(root),
      };
    const { row } = held;
    const revId = record(row.handed)?.revId;
    return {
      key,
      name: typeof revId === "string" ? revId : row.rowId,
      fields: record(row.handed ?? row.fields),
      merged: [...row.merged.map(({ field }) => field), ...(row.lazy ?? [])].map(root),
    };
  }

  /** {@link Seated} */
  clearMaterialized(rows: readonly { table: string; rowId: string }[]): void {
    this.source?.forget(rows);
    for (const { table, rowId } of rows) {
      this.#rows.delete(table, rowId);
      this.inserted.delete(rowId);
    }
  }

  /** {@link Written} */
  async changes(digests: Digests): Promise<Change[]> {
    const changes = [];
    for (const { table, id, inserted } of this.ledger.rows()) {
      const known = this.inserted.get(id) ?? (await this.known(table, id));
      const current = known === null ? null : Capture.bare(known);
      if (
        current === null
          ? inserted
          : !inserted &&
            (this.#holding.get(table, id)?.read === true || !this.replaced.has(table, id))
      )
        continue;
      const change = digests.change(
        this.installation,
        table,
        id,
        current,
        inserted,
        Embedded.decode(known).pairs,
      );
      if (change !== undefined) changes.push(change);
    }
    return changes;
  }

  /** {@link Removed} */
  protected merging(
    table: string,
    value: PatchValue<GenericDocument>,
    whole: boolean,
    current: GenericDocument | null,
  ): ReadonlyMap<string, ConvexValue | undefined> {
    const merged = new Map<string, ConvexValue | undefined>();
    const declared = this.installation.mergeFields.get(table);
    if (!declared) return merged;
    for (const field of whole ? declared.keys() : Object.keys(value)) {
      const definition = declared.get(field);
      if (definition === undefined || !(whole || Object.hasOwn(value, field))) continue;
      const held = Object.hasOwn(value, field) ? value[field] : undefined;
      Capture.present(table, field, held, definition.optional === true);
      const veiled = Capture.veils(value, current, field);
      // docs/spec/principles.yaml, Convex
      if (!veiled && held !== undefined)
        new Writes(this, this.installation).check(table, field, held);
      merged.set(field, veiled ? undefined : (held ?? null));
    }
    return merged;
  }

  /** {@link Removed} */
  protected merge(
    table: string,
    id: string,
    merged: ReadonlyMap<string, ConvexValue | undefined>,
  ): void {
    const restoring = this.#restoring.has(table, id);
    this.#restoring.delete(table, id);
    for (const [field, value] of merged) {
      if (value === undefined) {
        this.ledger.forget(table, id, field);
        continue;
      }
      this.ledger.write(table, id, field, value);
      if (restoring) this.#restores.add(table, id, field);
      else this.#restores.delete(table, id, field);
    }
  }
}

export const DELETE_FIELD = Symbol("delete field");

/** {@link Document} */
export function bounded(
  row: Record<string, unknown>,
  id: number | ((shortest: number) => number),
  admitted: ReadonlySet<string> = new Set(),
): Record<string, unknown> {
  let stored = row;
  for (const field of Object.keys(row)) {
    const value = row[field];
    if (value !== undefined && value !== DELETE_FIELD) continue;
    stored = Object.fromEntries(
      Object.entries(row).filter(([, held]) => held !== undefined && held !== DELETE_FIELD),
    );
    break;
  }
  const [fresh, kept] =
    admitted.size === 0 || Object.keys(stored).length > LIMITS.objectFields
      ? [stored, undefined]
      : [
          Object.fromEntries(Object.entries(stored).filter(([field]) => !admitted.has(field))),
          Object.fromEntries(Object.entries(stored).filter(([field]) => admitted.has(field))),
        ];
  let measured: ReturnType<typeof Value.measure>;
  try {
    measured = Value.measure(fresh);
  } catch (error) {
    if (error instanceof EmbeddedError) throw hostedFailure(error);
    throw error;
  }
  const { nesting } = measured;
  const own =
    kept === undefined
      ? measured.own
      : measured.own + DocumentSize.value(kept) - DocumentSize.value({});
  const shortest = DocumentSize.measure(stored, LIMITS.shortestId, own);
  const length = typeof id === "number" ? id : id(shortest);
  const bytes = stored._id === undefined ? shortest - LIMITS.shortestId + length : shortest;
  const oversized = DocumentSize.refusal(bytes) ?? Value.nested(nesting);
  if (oversized !== undefined) throw inadmissible("limitExceeded", oversized);
  return stored;
}

export function assignField(value: Record<string, unknown>, field: string, written: unknown): void {
  if (written === DELETE_FIELD) delete value[field];
  else
    Object.defineProperty(value, field, {
      value: written,
      writable: true,
      enumerable: true,
      configurable: true,
    });
}
