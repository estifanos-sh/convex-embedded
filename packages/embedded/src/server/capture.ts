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
import { ProjectedQuery } from "./hosted";
import { DocumentSize } from "../lib/size";
import { Lineages } from "./lineage";
import { Reads } from "./reads";
import { Watched } from "./watched";
import type { Bases } from "./bases";
import type { Added, Gone } from "../../../../docs/spec/sync/keys.yaml";
import type { Installation } from "./installation";
import type { Minted, Paginated, QueryRow } from "./query";
import { Bounds, type Keyring } from "./bounds";
import { Ledger } from "./ledger";
import type { Change, Digests } from "./digests";
import type { Root } from "./batch";
import { digest } from "../component/chunked/version";
import { Meter } from "../component/meter";
import { UnitRow } from "../component/unitrow";
import { compare } from "../lib/compare";
import { LIMITS } from "../lib/limits";
import { record } from "../lib/record";
import { Returned } from "../lib/returned";
import { Value } from "../client/value";
import { type Kind } from "../sequence/schema";
import { HeldKind } from "./held";
import { disclosedOf } from "./settles";
import { Veiled } from "./veiled";
import { Turn } from "./turn";
import { Cached } from "./cached";
import type { Views } from "./views";
import { Lent } from "./lent";
import type {
  Born,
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
import type { Unreturned } from "../../../../docs/spec/sync/pages.yaml";
import type { Ranked, Superseded as SupersededLaw } from "../../../../docs/spec/sync/peers.yaml";
import type { Rooted, Stated } from "../../../../docs/spec/fields/sealed.yaml";
import type { Written } from "../../../../docs/spec/mutations/settlement.yaml";
import type { Answered } from "../../../../docs/spec/sync/push.yaml";
import type { Deployment, Owned } from "../../../../docs/spec/mutations/replay.yaml";
import type { Seated, Serial } from "../../../../docs/spec/mutations/nested.yaml";
import type { Grown, Single } from "../../../../docs/spec/queries/pagination.yaml";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Document } from "../../../../docs/spec/runtime/limits/documents.yaml";
import type { Versioned } from "../../../../docs/spec/runtime/schema.yaml";
import type { Page } from "../../../../docs/spec/runtime/limits/transactions.yaml";

export type HostedReader = GenericDatabaseReader<GenericDataModel>;
export type HostedWriter = GenericDatabaseWriter<GenericDataModel>;
export type PatchValue<T> = { [P in keyof T]?: undefined extends T[P] ? T[P] | undefined : T[P] };

/** {@link Rendered} */
/** {@link Rooted} */
interface Deferred {
  readonly table: string;
  readonly row: string;
  readonly refuse: readonly Root["rooted"][];
  readonly message: string;
}

export class Capture implements HostedReader {
  protected readonly real: HostedReader;
  /** {@link Stated} */
  protected readonly ask: Pick<GenericQueryCtx<GenericDataModel>, "runQuery">;
  protected readonly tables: ReadonlySet<string>;
  /** {@link Deployment} */
  protected readonly hosted: ReadonlySet<string> = new Set();
  readonly ledger = new Ledger(async (table, id, field) => {
    const row = await this.known(table, id);
    return (row === null ? undefined : fieldValue(row, field)) ?? null;
  });
  protected readonly heads = new Rows<Map<string, ConvexValue>>();
  /** {@link Seated} */
  protected readonly raised = new Cells();
  /** {@link Born} */
  protected readonly born = new Cells();
  /** {@link Seated} */
  protected readonly before = new Rows<Map<string, ConvexValue | undefined>>();
  /** {@link Removed} */
  readonly #keyed = new Rows<Map<string, ConvexValue | undefined>>();
  protected readonly stored = new Cells();
  /** {@link Seated} */
  protected readonly departed = new Cells();
  readonly #digests = new Cells<{ readonly value: unknown; readonly digest: string }>();
  /** {@link Collected}, {@link Gone} */
  readonly dropped: { table: string; rowId: string; fields: string[] }[] = [];
  private readonly nested = new Map<string, QueryRow>();
  /** {@link Hold} */
  readonly #handed = new Rows<true>();
  /** {@link Hold} */
  readonly #transaction = new Rows<true>();
  readonly #members = new Map<string, QueryRow>();
  /** {@link Written} */
  readonly #read = new Rows<true>();
  /** {@link Written} */
  protected readonly replaced = new Rows<true>();
  /** {@link Ranked} */
  readonly #cells = new Rows<{ cells: Set<string>; stored: Embedded }>();
  /** {@link Ranked} */
  readonly #placements = new Map<string, { unit: Placement; units: ArrayBuffer }>();
  /** {@link Ranked} */
  #placing = false;
  /** {@link Ranked} */
  #named: { held: ArrayBuffer; cells: ReadonlySet<string> } | undefined;
  /** {@link Ranked} */
  readonly #rooms = new Map<string, ArrayBuffer>();
  /** {@link SupersededLaw} */
  #watched: Watched | undefined;
  /** {@link Patch} */
  readonly #restoring = new Rows<true>();
  /** {@link Patch} */
  readonly #restores = new Cells();
  /** {@link Added} */
  #moved = false;
  /** {@link Accessors} */
  readonly #returned = new Returned();
  /** {@link Unreturned} */
  readonly #objects = new WeakMap<
    object,
    { readonly key: string; readonly tops: ReadonlySet<string>; readonly lent: Lent }
  >();
  #sealed = false;
  readonly #rows = new Cached();
  /** {@link Answered} */
  protected readonly inserted = new Map<string, GenericDocument>();
  /** {@link Rooted} */
  readonly #admitted = new Map<GenericId<string>, string>();
  /** {@link Rooted} */
  protected deferred:
    | { readonly fields: Rows<Map<string, Deferred>>; readonly rows: Rows<Deferred> }
    | undefined;
  /** {@link Rooted} */
  readonly #roots = new Rows<{
    table: string;
    row: string;
    rooted: Root["rooted"] | Promise<Root["rooted"]>;
  }>();
  readonly lineages: Lineages;
  readonly reads: Reads | undefined;
  bounds: Bounds;
  minted: Minted[] = [];
  /** {@link Single}, {@link Page}, {@link Grown} */
  paging: Paginated | undefined;
  readonly meter: Meter;
  readonly turn = new Turn(this);
  constructor(
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "db" | "runQuery" | "meta">,
    protected readonly installation: Installation,
    protected readonly source: Bases | undefined,
    paging = false,
    keys?: Keyring,
    readonly views?: Views,
  ) {
    this.real = ctx.db;
    this.ask = ctx;
    this.meter = new Meter(ctx);
    this.bounds = new Bounds(ctx, installation.component.rows.span, keys);
    this.lineages = new Lineages(ctx, installation, {
      get: async (table, id) => await this.row(table, id),
    });
    this.tables = new Set([...installation.tableNames, ...installation.remoteTables]);
    this.reads = paging ? new Reads(installation.indexes) : undefined;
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
    return this.turn.through(this.real.system);
  }

  holds(table: string, id: string): boolean {
    return this.lineages.holds(table, id);
  }

  normalizeId<T extends string>(table: T, id: string): GenericId<T> | null {
    return this.real.normalizeId(table, id);
  }

  async get(
    ...address: [id: GenericId<string>] | [table: string, id: GenericId<string>]
  ): Promise<GenericDocument | null> {
    const [table, id] =
      address.length === 2 ? address : this.lineages.address(address[0], this.tables);
    if (table === undefined || id === undefined) return null;
    if (this.hosted.has(table)) return await this.turn.after(() => this.real.get(table, id));
    ensureReplicatedTable(this.installation.tableNames, table);
    return await this.turn.after(
      async () => await this.#held(table, await this.#joined(table, id)),
    );
  }

  query(table: string): ProjectedQuery | ReturnType<HostedReader["query"]> {
    if (this.hosted.has(table)) return this.turn.through(this.real.query(table));
    ensureReplicatedTable(this.installation.tableNames, table);
    return new ProjectedQuery(this, table, { kind: "initial", inner: this.real.query(table) });
  }

  /** {@link Rooted} */
  protected async audience(
    at: { readonly table: string; readonly rowId: string; readonly field: string },
    table: string,
    id: GenericId<string> | null,
    keyless: boolean,
    message: string,
  ): Promise<void> {
    const refuse: Root["rooted"][] = keyless ? ["keyed", "unrooted"] : ["keyless"];
    if (
      id !== null &&
      this.installation.placements.keyed[table] !== undefined &&
      !this.ledger.inserted(id) &&
      this.deferred !== undefined
    ) {
      const deferred = {
        table,
        row: await this.lineages.lineage(table, id),
        refuse,
        message,
      };
      const { fields } = this.deferred;
      const held = fields.get(at.table, at.rowId);
      if (held === undefined) fields.set(at.table, at.rowId, new Map([[at.field, deferred]]));
      else held.set(at.field, deferred);
      return;
    }
    if ((id !== null && (await this.keyless(table, id))) !== keyless)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", message);
  }

  /** {@link Rooted} */
  async argued(table: string, id: GenericId<string> | null, message: string): Promise<void> {
    if (id === null || !(await this.stated(table, id)))
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", message);
    await this.audience({ table, rowId: id, field: "" }, table, id, true, message);
  }

  /** {@link Rooted} */
  deferRoots(): void {
    this.deferred = { fields: new Rows(), rows: new Rows() };
  }

  /** {@link Rooted} */
  cross(): Deferred[] {
    const deferred = this.#deferred;
    this.deferred = undefined;
    return deferred;
  }

  /** {@link Rooted} */
  protected undefer(table: string, rowId: string): void {
    this.deferred?.fields.delete(table, rowId);
  }

  /** {@link Rooted} */
  get #deferred(): Deferred[] {
    const deferred = this.deferred;
    if (deferred === undefined) return [];
    return [
      ...[...deferred.fields.entries()].flatMap(([, , held]) => [...held.values()]),
      ...[...deferred.rows.entries()].map(([, , held]) => held),
    ];
  }

  /** {@link Rooted} */
  async audited(): Promise<void> {
    for (const { table, row, refuse, message } of this.#deferred)
      if (refuse.includes(await this.#rooting(table, row)))
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", message);
  }

  /** {@link Rooted} */
  async keyless(table: string, id: GenericId<string>): Promise<boolean> {
    if (this.installation.placements.keyed[table] === undefined) return false;
    if (!this.ledger.inserted(id))
      return (await this.#rooting(table, await this.lineages.lineage(table, id))) === "keyless";
    const admitted = await this.stated(table, id, this.inserted.get(id));
    if (admitted) this.#admitted.set(id, table);
    return admitted;
  }

  /** {@link Rooted} */
  async #rooting(table: string, row: string): Promise<Root["rooted"]> {
    const held = this.#roots.get(table, row);
    if (held !== undefined) return await held.rooted;
    const asked = this.ask.runQuery(this.installation.component.keyrings.rooted, { table, row });
    this.#roots.set(table, row, { table, row, rooted: asked });
    const rooted = await asked;
    this.#roots.set(table, row, { table, row, rooted });
    return rooted;
  }

  /** {@link Rooted} */
  rooting(roots: readonly Root[]): void {
    for (const root of roots) {
      this.#roots.set(root.table, root.row, root);
      if (root.read === undefined) continue;
      if (this.#rows.has(root.table, root.read.rowId)) continue;
      this.#rows.stood(root.table, root.read.rowId, root.read.row);
      this.lineages.learn(root.table, root.read.rowId);
    }
  }

  /** {@link Rooted} */
  async stated(table: string, id: GenericId<string>, inserted?: GenericDocument): Promise<boolean> {
    const keyed = this.installation.placements.keyed[table];
    if (keyed === undefined) return false;
    const stated = (inserted ?? (await this.row(table, id)))?.[keyed.field];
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
      if (this.deferred !== undefined)
        this.deferred.rows.set(table, id, {
          table,
          row: lineage,
          refuse: ["keyed"],
          message,
        });
      else if ((await this.#rooting(table, lineage)) === "keyed")
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", message);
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
    if (row === undefined) this.source?.forget([{ table, rowId: id }]);
    this.#rows.wrote(table, id, row);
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

  /** {@link Added} */
  touches(tables: ReadonlyMap<string, unknown>): boolean {
    if (this.#moved) return true;
    for (const { table, inserted, deleted } of this.ledger.rows())
      if ((inserted || deleted) && tables.has(table)) return true;
    return false;
  }

  /** {@link Added} */
  protected move(table: string, current: GenericDocument | null, next: GenericDocument): void {
    const readers = this.installation.memberships.get(table);
    if (readers === undefined || current === null) return;
    this.#moved ||= [readers.field, readers.audience].some(
      (field) => !Object.is(current[field], next[field]),
    );
  }

  /** {@link Seated} */
  leave(heads: readonly { table: string; rowId: string; name: string }[]): void {
    for (const { table, rowId, name } of heads) {
      const held = this.before.get(table, rowId);
      const current = this.#rows.value(table, rowId);
      if (
        this.ledger.inserted(rowId) ||
        this.born.has(table, rowId, name) ||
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
    const hashed = digest(value);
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

  head(table: string, rowId: string, field: string, read: ConvexValue, born = false): void {
    const held = this.heads.get(table, rowId) ?? new Map<string, ConvexValue>();
    held.set(field, read);
    this.heads.set(table, rowId, held);
    if (born) this.born.add(table, rowId, field);
  }

  /** {@link Snapshot} */
  protected headed(
    table: string,
    id: string,
    row: GenericDocument,
    written: (field: string) => boolean,
  ): GenericDocument {
    const heads = this.heads.get(table, id);
    if (heads === undefined) return row;
    const sized: GenericDocument = { ...row };
    for (const [field, read] of heads) if (!written(field)) assignField(sized, field, read);
    return sized;
  }

  /** {@link Born} */
  bear(table: string, rowId: string, field: string): void {
    this.born.add(table, rowId, field);
  }

  /** {@link Seated} */
  lifted(table: string, rowId: string, field: string): boolean {
    return this.raised.has(table, rowId, field);
  }

  /** {@link Seated} */
  forget(fields: readonly { table: string; rowId: string; field: string }[]): void {
    for (const { table, rowId, field } of fields) {
      const held = this.heads.get(table, rowId);
      held?.delete(field);
      if (held?.size === 0) this.heads.delete(table, rowId);
    }
  }

  /** {@link Hold} */
  handed(table: string, rowId: string): boolean {
    return this.#handed.has(table, rowId);
  }

  /** {@link Hold} */
  transacted(table: string, rowId: string): boolean {
    return (
      this.#transaction.has(table, rowId) ||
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
    await this.known(table, id);
    await this.#stamp(table, id);
    return await this.#held(table, this.#rows.value(table, id) ?? null);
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
      this.#transaction.set(table, id, true);
      this.lineages.learn(table, id);
      return current;
    }
    const snapped = this.ledger.inserted(id) ? undefined : await this.source?.read(table, id);
    const current = snapped === undefined ? await this.real.get(table, id) : snapped;
    if (snapped === undefined) {
      this.#transaction.set(table, id, true);
      this.#rows.read(table, id, current);
    } else this.#rows.stood(table, id, current);
    if (current !== null) this.lineages.learn(table, id);
    return current;
  }

  /** {@link Inserted} */
  async #stamp(table: string, id: string): Promise<void> {
    const read = this.#rows.ask(table, id, async () => {
      const found = this.real.normalizeId(table, id);
      return found === null ? null : await this.real.get(table, found);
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
  async #joined(table: string, id: GenericId<string>): Promise<GenericDocument | null> {
    if (!this.#rows.has(table, id) && this.ledger.inserted(id)) await this.row(table, id);
    await this.#stamp(table, id);
    const entry = this.#rows.get(table, id);
    if (entry !== undefined && entry.kind !== "stood") return this.#rows.value(table, id) ?? null;
    const current = await this.real.get(table, id);
    this.#transaction.set(table, id, true);
    this.#rows.read(table, id, current);
    if (current !== null) this.lineages.learn(table, id);
    return current;
  }

  async #held(table: string, row: GenericDocument | null): Promise<GenericDocument | null> {
    return row === null ? null : ((await this.projected(table, [row], false, []))[0] ?? null);
  }

  async project(
    table: string,
    row: GenericDocument | null,
    met: readonly string[] = [],
  ): Promise<GenericDocument | null> {
    return row === null ? null : ((await this.projectRows(table, [row], met))[0] ?? null);
  }

  async projectRows(
    table: string,
    values: GenericDocument[],
    met: readonly string[] = [],
  ): Promise<GenericDocument[]> {
    return await this.projected(table, values, true, met);
  }

  indexed(table: string, index: string): readonly string[] {
    return this.installation.indexes.get(table)?.get(index) ?? [];
  }

  /** {@link Snapshot}, {@link Absent} */
  protected async projected(
    table: string,
    values: GenericDocument[],
    queried: boolean,
    _met: readonly string[],
  ): Promise<GenericDocument[]> {
    const declared = this.installation.mergeFields.get(table);
    if (declared === undefined && this.reads === undefined)
      return values.map((value) =>
        queried ? Capture.bare(value) : new Lent(undefined, table, value, new Map(), value).row,
      );
    const out: GenericDocument[] = [];
    const mergeFields = declared === undefined ? [] : [...declared.keys()];
    for (const value of values) {
      const { rowId, row, viewing } = await this.overlaid(table, value, declared);
      this.#view(row, table, value, viewing);
      const embedded = Embedded.decode(row);
      const fields = Capture.bare(row);
      const kinds = this.installation.kinds.get(table);
      const captured: QueryRow = {
        table,
        rowId,
        fields,
        /** {@link Capability} */
        merged: mergeFields
          .filter(
            (field) =>
              fieldValue(fields, field) !== undefined && Veiled.decode(fields[field]) === undefined,
          )
          .map((field) => ({
            field,
            digest: disclosedOf(value, field, HeldKind.decode(kinds?.get(field))),
          })),
      };
      const versions = embedded.shown;
      if (versions !== undefined) captured.embedded = versions;
      const units = embedded.units;
      if (units.length > 0) captured.units = units;
      Object.assign(captured, Embedded.inline(embedded));
      this.#members.set(rowId, captured);
      /** {@link Owned} */
      out.push(this.#lent(table, rowId, declared, fields));
    }
    return out;
  }

  /** {@link Snapshot} */
  protected async overlaid(
    table: string,
    value: GenericDocument,
    declared: ReadonlyMap<string, unknown> | undefined,
  ): Promise<{ rowId: string; row: GenericDocument; viewing: Map<string, Kind> }> {
    const rowId = typeof value._id === "string" ? value._id : "";
    this.lineages.learn(table, rowId);
    const row: GenericDocument = declared === undefined ? value : { ...value };
    const viewing =
      declared === undefined || this.views === undefined
        ? new Map<string, Kind>()
        : this.views.held(table, value);
    if (declared === undefined) return { rowId, row, viewing };
    for (const [field, held] of Object.entries((await this.source?.overlay(table, value)) ?? {}))
      assignField(row, field, held ?? DELETE_FIELD);
    for (const [field, read] of this.heads.get(table, rowId) ?? []) {
      viewing.delete(field);
      assignField(row, field, read);
    }
    for (const [field, written] of this.ledger.written(table, rowId)) {
      viewing.delete(field);
      assignField(row, field, written === null ? DELETE_FIELD : written);
    }
    return { rowId, row, viewing };
  }

  /** {@link Hold}, {@link SupersededLaw} */
  protected entered(
    table: string,
    stored: GenericDocument,
    { rowId, row, viewing }: { rowId: string; row: GenericDocument; viewing: Map<string, Kind> },
    queried: boolean,
    met: readonly string[],
  ): GenericDocument {
    this.#handed.set(table, rowId, true);
    if (queried) this.#transaction.set(table, rowId, true);
    const entry = this.#rows.get(table, rowId);
    if (queried && (entry === undefined || entry.kind === "stood"))
      this.#rows.read(table, rowId, stored);
    else if (queried) this.#rows.stamped(table, rowId, stored);
    this.#read.set(table, rowId, true);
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
    for (const [name, kind] of viewing)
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

  /** {@link Versioned} */
  protected static bare(this: void, row: GenericDocument): GenericDocument {
    if (!Object.hasOwn(row, EMBEDDED)) return row;
    const { [EMBEDDED]: _held, ...rest } = row;
    return rest;
  }

  add(rows: QueryRow[]): void {
    for (const row of rows) {
      this.#handed.set(row.table, row.rowId, true);
      if (!this.#members.has(row.rowId)) this.#members.set(row.rowId, row);
      this.nested.set(row.rowId, row);
      for (const { field } of row.merged) this.#note(row.rowId, root(field));
    }
  }

  /** {@link Ranked} */
  get cells(): Rows<{ readonly cells: ReadonlySet<string> }> {
    return this.#cells;
  }

  /** {@link Ranked} */
  place(): void {
    this.#placing = true;
  }

  /** {@link Ranked} */
  get placed(): Placed[] {
    if (!this.#placing) return [];
    return [...this.#cells.entries()].flatMap(([table, rowId]) => {
      if (!this.ledger.inserted(rowId)) return [];
      const row = this.left(table, rowId);
      const placed = this.#unit(table, rowId, row, Embedded.decode(row));
      return placed === undefined ? [] : [{ table, rowId, ...placed.unit }];
    });
  }

  /** {@link Ranked} */
  protected placement(
    table: string,
    id: string,
    row: GenericDocument,
    embedded: Embedded,
  ): ConvexValue | undefined {
    const placed = this.#unit(table, id, row, embedded);
    if (placed === undefined) return undefined;
    const { unit, units } = placed;
    return (
      (this.#cells.get(table, id)?.stored.held === embedded.held
        ? embedded.housed(units, unit.room ?? embedded.room)
        : embedded.placing([unit])
      ).value ?? {}
    );
  }

  /** {@link Ranked} */
  #sourced(stored: Embedded): ReadonlySet<string> {
    const { held } = stored;
    if (held === undefined) return new Set();
    const last = this.#named;
    if (last !== undefined && Capture.#same(last.held, held)) return last.cells;
    const cells = Embedded.cells(stored.named);
    this.#named = { held, cells };
    return cells;
  }

  /** {@link Ranked} */
  static #same(this: void, left: ArrayBuffer | undefined, right: ArrayBuffer | undefined): boolean {
    if (left === right) return true;
    if (left === undefined || right === undefined || left.byteLength !== right.byteLength)
      return false;
    const a = new Uint8Array(left);
    const b = new Uint8Array(right);
    for (let at = 0; at < a.length; at++) if (a[at] !== b[at]) return false;
    return true;
  }

  /** {@link Ranked} */
  static #spelled(this: void, bytes: ArrayBuffer | undefined): string {
    if (bytes === undefined) return "";
    const all = new Uint8Array(bytes);
    let spelled = `${all.length}:`;
    for (let at = 0; at < all.length; at += 4096)
      spelled += String.fromCharCode(...all.subarray(at, at + 4096));
    return spelled;
  }

  /** {@link Ranked} */
  #unit(
    table: string,
    rowId: string,
    row: GenericDocument | undefined,
    now: Embedded,
  ): { unit: Placement; units: ArrayBuffer } | undefined {
    const written = this.#cells.get(table, rowId);
    if (
      !this.#placing ||
      row === undefined ||
      written === undefined ||
      written.cells.size === 0 ||
      !this.installation.roomed(table)
    )
      return undefined;
    const room = this.installation.room(table, rowId, row, now);
    const { stored } = written;
    let digest = typeof room === "string" ? this.#rooms.get(room) : undefined;
    if (typeof room === "string" && digest === undefined)
      this.#rooms.set(room, (digest = UnitRow.room(room)));
    const moves = digest !== undefined && !Capture.#same(digest, stored.room);
    const cells: string[] = [];
    if (moves) cells.push(...written.cells);
    else {
      const sourced = this.#sourced(stored);
      for (const cell of written.cells) if (!sourced.has(cell)) cells.push(cell);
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

  /** {@link Ranked} */
  left(table: string, id: string): GenericDocument | undefined {
    return this.#rows.value(table, id) ?? this.inserted.get(id) ?? undefined;
  }

  /** {@link SupersededLaw} */
  watch(): void {
    this.#watched ??= new Watched();
  }

  /** {@link SupersededLaw} */
  get fields(): Cells {
    return this.#watched?.fields ?? new Cells();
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

  protected cell(table: string, id: string, fields: readonly string[], stored: Embedded): void {
    let written = this.#cells.get(table, id);
    if (written === undefined) {
      written = { cells: new Set<string>(), stored };
      this.#cells.set(table, id, written);
    }
    for (const field of fields) if (!field.startsWith("_")) written.cells.add(field);
  }

  /** {@link Accessors} */
  #lent(
    table: string,
    key: string,
    declared: ReadonlyMap<string, unknown> | undefined,
    fields: GenericDocument,
  ): GenericDocument {
    if (declared === undefined || this.#sealed)
      return new Lent(undefined, table, fields, new Map(), fields).row;
    const tops = new Set([...declared.keys()].map(root));
    const lent = new Lent(undefined, table, fields, new Map(), fields, {
      tops,
      note: (top) => this.#note(key, top),
    });
    this.#objects.set(lent.row, { key, tops, lent });
    return lent.row;
  }

  #note(key: string, top: string): void {
    if (!this.#sealed) this.#returned.read(key, top);
  }

  /** {@link Wrote} */
  answer(result: unknown): unknown {
    this.#sealed = true;
    return this.#returned.wrote(result, (row) => {
      const tracked = this.#objects.get(row);
      return (
        tracked && {
          name: tracked.key,
          handed: (top: string) => tracked.tops.has(top) && tracked.lent.handed(top),
        }
      );
    });
  }

  /** {@link Accessors}, {@link Capability} */
  read(result?: unknown): QueryRow[] {
    this.#sealed = true;
    this.#watched?.seal();
    const out: QueryRow[] = [];
    for (const [key, row] of this.#members) {
      if (result === undefined || row.merged.length === 0 || this.nested.get(key) === row) {
        out.push(row);
        continue;
      }
      const lazy = row.merged.flatMap(({ field }) =>
        !this.#returned.has(key, root(field)) && fieldValue(row.fields, field) !== undefined
          ? [field]
          : [],
      );
      if (lazy.length === 0) {
        out.push(row);
        continue;
      }
      const fields: GenericDocument = { ...row.fields };
      const lazied = new Set(lazy);
      for (const top of new Set(lazy.map(root))) delete fields[top];
      out.push({
        ...row,
        fields,
        merged: row.merged.filter(({ field }) => !lazied.has(field)),
        lazy,
      });
    }
    return out;
  }

  /** {@link Unreturned} */
  returned(result: unknown, rows: readonly QueryRow[]): ReadonlySet<QueryRow> {
    const handed = rows.map((row) => {
      const fields = record(row.handed ?? row.fields);
      const revId = record(row.handed)?.revId;
      return {
        name: typeof revId === "string" ? revId : row.rowId,
        fields,
        merged: [...row.merged.map(({ field }) => field), ...(row.lazy ?? [])].map(root),
        row,
      };
    });
    return new Set([...this.#returned.returned(result, handed)].map(({ row }) => row));
  }

  /** {@link Seated} */
  clearMaterialized(rows?: readonly { table: string; rowId: string }[]): void {
    this.source?.forget(rows);
    if (rows === undefined) {
      this.#rows.clear();
      this.inserted.clear();
    } else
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
          : !inserted && (this.#read.has(table, id) || !this.replaced.has(table, id))
      )
        continue;
      const change = digests.change(
        this.installation,
        table,
        id,
        current,
        inserted,
        known === null ? {} : Embedded.inline({ refs: Embedded.decode(known).refs }),
      );
      if (change !== undefined) changes.push(change);
    }
    return changes;
  }

  /** {@link Removed} */
  protected collaborative(
    table: string,
    id: string,
    value: PatchValue<GenericDocument>,
    whole: boolean,
  ): void {
    const restoring = this.#restoring.has(table, id);
    this.#restoring.delete(table, id);
    const declared = this.installation.mergeFields.get(table);
    if (!declared) return;
    for (const field of whole ? declared.keys() : Object.keys(value)) {
      const definition = declared.get(field);
      if (definition === undefined || Veiled.decode(value[field]) !== undefined) continue;
      const named = Object.hasOwn(value, field) && value[field] !== undefined;
      const removed = !named && (whole || Object.hasOwn(value, field));
      if (!named && !removed) continue;
      if (removed && definition.optional !== true)
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `${whole ? "replace names" : "patch removes"} a required collaborative field; ${table}.${field} is missing`,
        );
      if (named && value[field] === null)
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `${table}.${field} is a collaborative field, which holds no null`,
        );
      this.ledger.write(table, id, field, named ? (value[field] ?? null) : null);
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
