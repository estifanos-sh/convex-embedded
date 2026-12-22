import { EmbeddedError, hostedError, hostedFailure, inadmissible } from "../lib/error";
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
import type { Root, Seat } from "./batch";
import { Folds } from "./folds";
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
import type { Views } from "./views";
import type {
  Born,
  Collected,
  Faithful,
  Hold,
  Hosted,
  Inserted,
  Prepared,
  Reads as Needed,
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
import type { Stands } from "./stands";
import type { Miss } from "./missed";
import type { Document } from "../../../../docs/spec/runtime/limits/documents.yaml";
import type { Versioned } from "../../../../docs/spec/runtime/schema.yaml";
import type { Page } from "../../../../docs/spec/runtime/limits/transactions.yaml";

export type HostedReader = GenericDatabaseReader<GenericDataModel>;
export type HostedWriter = GenericDatabaseWriter<GenericDataModel>;
export type PatchValue<T> = { [P in keyof T]?: undefined extends T[P] ? T[P] | undefined : T[P] };

export function memberKey(table: string, rowId: string): string {
  return `${table}\u0000${rowId}`;
}

export function memberOf(key: string): { table: string; rowId: string } {
  const [table = "", rowId = ""] = key.split("\u0000");
  return { table, rowId };
}

/** {@link Rendered} */
/** {@link Rooted} */
interface Deferred {
  readonly table: string;
  readonly row: string;
  readonly refuse: readonly Root["rooted"][];
  readonly message: string;
}

/** {@link Inserted} */
type Stamp =
  | { readonly kind: "unstamped" }
  | { readonly kind: "asked"; readonly read: Promise<GenericDocument | null> };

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
  protected readonly heads = new Map<string, Map<string, ConvexValue>>();
  /** {@link Seated} */
  protected readonly forgotten = new Set<string>();
  /** {@link Seated} */
  protected readonly raised = new Set<string>();
  /** {@link Born} */
  protected readonly born = new Set<string>();
  protected stands: { readonly stands: Stands; readonly rows: ReadonlySet<string> } | undefined;
  /** {@link Needed} */
  #need: { readonly tables: ReadonlySet<string>; readonly rows: ReadonlySet<string> } | undefined;
  readonly #missed = new Map<string, Miss>();
  /** {@link Seated} */
  protected readonly before = new Map<string, Map<string, ConvexValue | undefined>>();
  /** {@link Removed} */
  readonly #keyed = new Map<string, Map<string, ConvexValue | undefined>>();
  protected readonly stored = new Set<string>();
  /** {@link Seated} */
  protected readonly departed = new Set<string>();
  readonly #digests = new Map<string, { readonly value: unknown; readonly digest: string }>();
  /** {@link Collected}, {@link Gone} */
  readonly dropped: { table: string; rowId: string; fields: string[] }[] = [];
  private readonly nested = new Map<string, QueryRow>();
  /** {@link Hold} */
  readonly #handed = new Set<string>();
  /** {@link Hold} */
  readonly #transaction = new Set<string>();
  readonly #members = new Map<string, QueryRow>();
  /** {@link Written} */
  readonly #read = new Set<string>();
  /** {@link Written} */
  protected readonly replaced = new Set<string>();
  /** {@link Ranked} */
  readonly #cells = new Map<string, { cells: Set<string>; stored: Embedded }>();
  /** {@link Ranked} */
  readonly #placements = new Map<string, { unit: Placement; units: ArrayBuffer }>();
  /** {@link Ranked} */
  #placing = false;
  /** {@link Ranked} */
  #named: { units: Uint8Array; cells: ReadonlySet<string> } | undefined;
  /** {@link Ranked} */
  readonly #rooms = new Map<string, ArrayBuffer>();
  /** {@link SupersededLaw} */
  #watched: Watched | undefined;
  /** {@link Patch} */
  readonly #restoring = new Set<string>();
  /** {@link Patch} */
  readonly #restores = new Set<string>();
  /** {@link Added} */
  #moved = false;
  /** {@link Accessors} */
  readonly #returned = new Returned();
  /** {@link Unreturned} */
  readonly #objects = new WeakMap<
    object,
    { readonly key: string; readonly accessors: Map<string, unknown> }
  >();
  #sealed = false;
  readonly #rows = new Map<string, GenericDocument | null>();
  /** {@link Answered} */
  protected readonly inserted = new Map<string, GenericDocument>();
  /** {@link Rooted} */
  readonly #admitted = new Map<GenericId<string>, string>();
  /** {@link Rooted} */
  protected deferred: Map<string, Deferred> | undefined;
  /** {@link Rooted} */
  readonly #roots = new Map<
    string,
    { table: string; row: string; rooted: Root["rooted"] | Promise<Root["rooted"]> }
  >();
  /** {@link Snapshot} */
  readonly #snapshot = new Set<string>();
  /** {@link Inserted} */
  readonly #unstamped = new Map<string, Stamp>();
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
    key: string,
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
      this.deferred.set(key, {
        table,
        row: await this.lineages.lineage(table, id),
        refuse,
        message,
      });
      return;
    }
    if ((id !== null && (await this.keyless(table, id))) !== keyless)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", message);
  }

  /** {@link Rooted} */
  async argued(table: string, id: GenericId<string> | null, message: string): Promise<void> {
    if (id === null || !(await this.stated(table, id)))
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", message);
    await this.audience(`${memberKey(table, id)}\u0000`, table, id, true, message);
  }

  /** {@link Rooted} */
  deferRoots(): void {
    this.deferred = new Map();
  }

  /** {@link Rooted} */
  cross(): Deferred[] {
    const deferred = [...(this.deferred?.values() ?? [])];
    this.deferred = undefined;
    return deferred;
  }

  /** {@link Rooted} */
  protected undefer(table: string, rowId: string): void {
    const prefix = `${memberKey(table, rowId)}\u0000`;
    for (const key of this.deferred?.keys() ?? [])
      if (key.startsWith(prefix)) this.deferred?.delete(key);
  }

  /** {@link Rooted} */
  async audited(): Promise<void> {
    for (const { table, row, refuse, message } of this.deferred?.values() ?? [])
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
    const key = memberKey(table, row);
    const held = this.#roots.get(key);
    if (held !== undefined) return await held.rooted;
    const asked = this.ask.runQuery(this.installation.component.keyrings.rooted, { table, row });
    this.#roots.set(key, { table, row, rooted: asked });
    const rooted = await asked;
    this.#roots.set(key, { table, row, rooted });
    return rooted;
  }

  /** {@link Rooted} */
  rooting(roots: readonly Root[]): void {
    for (const root of roots) {
      this.#roots.set(memberKey(root.table, root.row), root);
      if (root.read === undefined) continue;
      const key = memberKey(root.table, root.read.rowId);
      if (this.#rows.has(key)) continue;
      this.#rows.set(key, root.read.row);
      this.#snapshot.add(key);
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
        this.deferred.set(memberKey(table, id), {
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
    if (current === null || this.#snapshot.has(memberKey(table, id))) return true;
    if (written === undefined) return !Value.equal(current, next);
    return [...written.filter((field) => field !== EMBEDDED), EMBEDDED].some(
      (field) => !Value.equal(current[field], next[field]),
    );
  }

  protected wrote(table: string, id: string, row: GenericDocument | null | undefined): void {
    const key = memberKey(table, id);
    this.#snapshot.delete(key);
    this.inserted.delete(id);
    if (row === undefined) this.#unstamped.delete(key);
    if (row === undefined) this.source?.forget([{ table, rowId: id }]);
    if (row === undefined) this.#rows.delete(key);
    else this.#rows.set(key, row);
  }

  /** {@link Seated} */
  get held(): Array<{ table: string; rowId: string; field: string; value?: ConvexValue }> {
    return [...this.before].flatMap(([key, fields]) => {
      const { table, rowId } = memberOf(key);
      return [...fields].map(([field, value]) =>
        value === undefined ? { table, rowId, field } : { table, rowId, field, value },
      );
    });
  }

  hold(
    held: readonly { table: string; rowId: string; field: string; value?: ConvexValue }[],
  ): void {
    for (const { table, rowId, field, value } of held) {
      const key = memberKey(table, rowId);
      const fields = this.before.get(key) ?? new Map<string, ConvexValue | undefined>();
      this.before.set(key, fields);
      if (fields.has(field)) continue;
      const run = this.stands?.stands.take(table, rowId, field);
      fields.set(field, run === undefined ? value : run.before);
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

  protected get made(): Set<string> {
    return new Set(
      [...this.ledger.rows()].flatMap(({ table, id, inserted: made }) =>
        made ? [memberKey(table, id)] : [],
      ),
    );
  }

  /** {@link Seated} */
  leave(heads: readonly { table: string; rowId: string; name: string }[]): void {
    const inserted = this.made;
    for (const { table, rowId, name } of heads) {
      const key = memberKey(table, rowId);
      const at = `${key}\u0000${name}`;
      const held = this.before.get(key);
      const current = this.#rows.get(key);
      if (
        inserted.has(key) ||
        this.born.has(at) ||
        this.stored.has(at) ||
        held === undefined ||
        current === undefined ||
        current === null
      )
        continue;
      const before = held.get(name);
      if (before === undefined || current[name] === undefined) continue;
      this.departed.add(at);
      this.stands?.stands.leave(table, rowId, name, before);
    }
  }

  digest(table: string, rowId: string, name: string, value: unknown): string {
    const at = `${memberKey(table, rowId)}\u0000${name}`;
    const held = this.#digests.get(at);
    if (held !== undefined && held.value === value) return held.digest;
    const hashed = digest(value);
    this.#digests.set(at, { value, digest: hashed });
    return hashed;
  }

  /** {@link Seated} */
  get seats(): Map<string, Seat> {
    const out = new Map<string, Seat>();
    for (const at of this.departed) {
      const [table = "", rowId = "", name = ""] = at.split("\u0000");
      const held = this.#rows.get(memberKey(table, rowId));
      const current =
        held === undefined || held === null ? held : this.#unstood(table, rowId, held);
      const value: unknown = current?.[name];
      if (current === undefined || current === null || value === undefined) continue;
      out.set(at, {
        digest: this.digest(table, rowId, name, value),
        rest: Folds.rest(current, name),
        ...Capture.#entries(current),
        bytes: DocumentSize.value(current),
      });
    }
    return out;
  }

  /** {@link Snapshot} */
  async again(rows: readonly { table: string; rowId: string }[]): Promise<void> {
    for (const { table, rowId } of rows) {
      const id = this.real.normalizeId(table, rowId);
      if (id === null) this.#rows.set(memberKey(table, rowId), null);
      else await this.row(table, id);
    }
  }

  /** {@link Prepared} */
  stand(stands: Stands, rows: ReadonlySet<string>): void {
    this.stands = { stands, rows };
  }

  /** {@link Needed} */
  need(tables: ReadonlySet<string>, rows: ReadonlySet<string>): void {
    this.#need = { tables, rows };
  }

  /** {@link Needed} */
  get missed(): readonly Miss[] {
    return [...this.#missed.values()];
  }

  #miss(table: string, rowId: string, key: string): void {
    const need = this.#need;
    if (
      need === undefined ||
      !need.tables.has(table) ||
      need.rows.has(key) ||
      this.stands?.rows.has(key) === true ||
      this.ledger.place(rowId) !== undefined
    )
      return;
    this.#missed.set(key, { table, rowId });
  }

  /** {@link Patch} */
  restore(table: string, rowId: string): void {
    this.#restoring.add(memberKey(table, rowId));
  }

  /** {@link Patch} */
  restored(table: string, rowId: string, name: string): boolean {
    return this.#restores.has(`${memberKey(table, rowId)}\u0000${name}`);
  }

  /** {@link Patch} */
  get restores(): Array<{ table: string; rowId: string; field: string }> {
    return [...this.#restores].map((at) => {
      const [table = "", rowId = "", field = ""] = at.split("\u0000");
      return { table, rowId, field };
    });
  }

  /** {@link Patch} */
  took(
    fields: readonly { table: string; rowId: string; field: string }[],
    restored: readonly { table: string; rowId: string; field: string }[],
  ): void {
    for (const { table, rowId, field } of fields)
      this.#restores.delete(`${memberKey(table, rowId)}\u0000${field}`);
    for (const { table, rowId, field } of restored)
      this.#restores.add(`${memberKey(table, rowId)}\u0000${field}`);
  }

  stood(table: string, rowId: string): ReadonlyMap<string, ConvexValue> | undefined {
    return this.stands?.stands.get(table, rowId, this.stands.rows);
  }

  head(table: string, rowId: string, field: string, read: ConvexValue, born = false): void {
    const key = memberKey(table, rowId);
    const held = this.heads.get(key) ?? new Map<string, ConvexValue>();
    held.set(field, read);
    this.heads.set(key, held);
    if (born) this.born.add(`${key}\u0000${field}`);
  }

  /** {@link Snapshot} */
  protected headed(
    table: string,
    id: string,
    row: GenericDocument,
    written: (field: string) => boolean,
  ): GenericDocument {
    const heads = this.heads.get(memberKey(table, id));
    if (heads === undefined) return row;
    const sized: GenericDocument = { ...row };
    for (const [field, read] of heads) if (!written(field)) assignField(sized, field, read);
    return sized;
  }

  /** {@link Born} */
  bear(table: string, rowId: string, field: string): void {
    this.born.add(`${memberKey(table, rowId)}\u0000${field}`);
  }

  /** {@link Seated} */
  lifted(table: string, rowId: string, field: string): boolean {
    return this.raised.has(`${memberKey(table, rowId)}\u0000${field}`);
  }

  /** {@link Seated} */
  forget(fields: readonly { table: string; rowId: string; field: string }[]): void {
    for (const { table, rowId, field } of fields) {
      const key = memberKey(table, rowId);
      this.forgotten.add(`${key}\u0000${field}`);
      const held = this.heads.get(key);
      held?.delete(field);
      if (held?.size === 0) this.heads.delete(key);
    }
  }

  /** {@link Hold} */
  handed(table: string, rowId: string): boolean {
    return this.#handed.has(memberKey(table, rowId));
  }

  /** {@link Hold} */
  transacted(table: string, rowId: string): boolean {
    const key = memberKey(table, rowId);
    return this.#transaction.has(key) || this.before.has(key) || this.ledger.plain(rowId);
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
    const held = this.#rows.get(memberKey(table, id));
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
    const key = memberKey(table, id);
    const held = this.#keyed.get(key) ?? new Map<string, ConvexValue | undefined>();
    this.#keyed.set(key, held);
    for (const field of presence.keys())
      if (!held.has(field)) held.set(field, fieldValue(current, field));
  }

  /** {@link Removed} */
  async found(table: string, id: string): Promise<GenericDocument | null> {
    const row = await this.base(table, id);
    const key = memberKey(table, id);
    const moved = this.#keyed.get(key);
    if (row === null || moved === undefined) return row;
    const seated = this.before.get(key);
    const out: GenericDocument = { ...row };
    for (const [field, value] of moved)
      if (seated?.has(field) !== true) assignField(out, field, value ?? DELETE_FIELD);
    return out;
  }

  /** {@link Seated} */
  async base(table: string, id: string): Promise<GenericDocument | null> {
    const row = await this.known(table, id);
    const held = this.before.get(memberKey(table, id));
    if (row === null) return row;
    const unstood = this.#unstood(table, id, row);
    if (held === undefined) return unstood;
    const based: GenericDocument = { ...unstood };
    for (const [field, value] of held) assignField(based, field, value ?? DELETE_FIELD);
    return based;
  }

  /** {@link Seated} */
  #unstood(table: string, id: string, row: GenericDocument): GenericDocument {
    const seats = this.stands?.stands.seats(table, id);
    if (seats === undefined) return row;
    const out: GenericDocument = { ...row };
    for (const [field, { before }] of seats) assignField(out, field, before ?? DELETE_FIELD);
    return out;
  }

  async visible(table: string, id: string): Promise<GenericDocument | null> {
    const row = await this.known(table, id);
    return await this.#held(
      table,
      (await this.#stamp(table, id)) ? (this.#rows.get(memberKey(table, id)) ?? null) : row,
    );
  }

  /** {@link Owned} */
  async row(table: string, id: GenericId<string>): Promise<GenericDocument | null> {
    const key = memberKey(table, id);
    const cached = this.#rows.get(key);
    if (cached !== undefined) return cached;
    const written = this.ledger.inserted(id) ? this.inserted.get(id) : undefined;
    if (written !== undefined) {
      // docs/spec/fields/log.yaml, Inserted
      const current: GenericDocument = { ...written, _id: id, _creationTime: 0 };
      this.#unstamped.set(key, { kind: "unstamped" });
      this.#transaction.add(key);
      this.#rows.set(key, current);
      this.lineages.learn(table, id);
      return current;
    }
    const snapped = this.ledger.inserted(id) ? undefined : await this.source?.read(table, id);
    const current = snapped === undefined ? await this.real.get(table, id) : snapped;
    (snapped === undefined ? this.#transaction : this.#snapshot).add(key);
    this.#rows.set(key, current);
    if (current !== null) this.lineages.learn(table, id);
    return current;
  }

  /** {@link Inserted} */
  async #stamp(table: string, id: string): Promise<boolean> {
    const key = memberKey(table, id);
    const stamp = this.#unstamped.get(key);
    if (stamp === undefined) return false;
    const found = this.real.normalizeId(table, id);
    const read =
      stamp.kind === "asked"
        ? stamp.read
        : found === null
          ? Promise.resolve(null)
          : this.real.get(table, found);
    if (stamp.kind === "unstamped") this.#unstamped.set(key, { kind: "asked", read });
    let stored: GenericDocument | null;
    try {
      stored = await read;
    } catch (error) {
      if (this.#pending(key, read)) this.#unstamped.set(key, { kind: "unstamped" });
      throw error;
    }
    if (!this.#pending(key, read)) return true;
    this.#unstamped.delete(key);
    const cached = this.#rows.get(key);
    if (stored !== null && cached !== undefined && cached !== null)
      this.#rows.set(key, { ...cached, _creationTime: stored._creationTime });
    return true;
  }

  #pending(key: string, read: Promise<GenericDocument | null>): boolean {
    const stamp = this.#unstamped.get(key);
    return stamp?.kind === "asked" && stamp.read === read;
  }

  /** {@link Hold} */
  async #joined(table: string, id: GenericId<string>): Promise<GenericDocument | null> {
    const key = memberKey(table, id);
    if (!this.#rows.has(key) && this.ledger.inserted(id)) await this.row(table, id);
    if (await this.#stamp(table, id)) return this.#rows.get(key) ?? null;
    const cached = this.#rows.get(key);
    if (cached !== undefined && !this.#snapshot.has(key)) return cached;
    const current = await this.real.get(table, id);
    this.#snapshot.delete(key);
    this.#transaction.add(key);
    this.#rows.set(key, current);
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
      return values.map((value) => Capture.bare(queried ? value : Value.clone(value)));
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
      out.push(this.#tracked(rowId, declared, Value.clone(fields)));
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
    const key = memberKey(table, rowId);
    this.#miss(table, rowId, key);
    for (const [field, held] of Object.entries((await this.source?.overlay(table, value)) ?? {}))
      assignField(row, field, held ?? DELETE_FIELD);
    for (const [field, read] of this.stood(table, rowId) ?? [])
      if (!this.forgotten.has(`${key}\u0000${field}`)) {
        viewing.delete(field);
        assignField(row, field, read);
      }
    for (const [field, read] of this.heads.get(key) ?? []) {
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
    const key = memberKey(table, rowId);
    this.#handed.add(key);
    if (queried) this.#transaction.add(key);
    if (queried && (!this.#rows.has(key) || this.#snapshot.has(key))) {
      this.#rows.set(key, stored);
      this.#snapshot.delete(key);
    }
    const cached = this.#rows.get(key);
    if (queried && this.#unstamped.delete(key) && cached !== undefined && cached !== null)
      this.#rows.set(key, { ...cached, _creationTime: stored._creationTime });
    this.#read.add(key);
    const handed = Value.clone(Capture.bare(row));
    this.#view(handed, table, stored, viewing);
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
        get: () => {
          const read = Value.clone(views.read(table, stored, name, kind));
          assignField(handed, name, read);
          return read;
        },
        set: (written: unknown) => {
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

  /** {@link Versioned} */
  static #entries(this: void, row: GenericDocument): { entries?: Record<string, unknown> } {
    const entries = Embedded.decode(row).shown;
    return entries === undefined ? {} : { entries };
  }

  add(rows: QueryRow[]): void {
    for (const row of rows) {
      this.#handed.add(memberKey(row.table, row.rowId));
      if (!this.#members.has(row.rowId)) this.#members.set(row.rowId, row);
      this.nested.set(row.rowId, row);
      for (const { field } of row.merged) this.#note(row.rowId, root(field));
    }
  }

  /** {@link Ranked} */
  get cells(): ReadonlyMap<string, { readonly cells: ReadonlySet<string> }> {
    return this.#cells;
  }

  /** {@link Ranked} */
  place(): void {
    this.#placing = true;
  }

  /** {@link Ranked} */
  get placed(): Placed[] {
    if (!this.#placing) return [];
    return [...this.#cells.keys()].flatMap((key) => {
      const { table, rowId } = memberOf(key);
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
      (this.#cells.get(memberKey(table, id))?.stored.held === embedded.held
        ? embedded.housed(units, unit.room ?? embedded.room)
        : embedded.placing([unit])
      ).value ?? {}
    );
  }

  /** {@link Ranked} */
  #sourced(stored: Embedded): ReadonlySet<string> {
    if (stored.held === undefined) return new Set();
    const units = new Uint8Array(stored.held);
    const last = this.#named;
    if (
      last !== undefined &&
      last.units.length === units.length &&
      last.units.every((byte, at) => byte === units[at])
    )
      return last.cells;
    const cells = Embedded.cells(stored.named);
    this.#named = { units, cells };
    return cells;
  }

  /** {@link Ranked} */
  static #same(this: void, left: ArrayBuffer | undefined, right: ArrayBuffer | undefined): boolean {
    if (left === right) return true;
    if (left === undefined || right === undefined || left.byteLength !== right.byteLength)
      return false;
    const [a, b] = [new Uint8Array(left), new Uint8Array(right)];
    return a.every((byte, at) => byte === b[at]);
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
    const written = this.#cells.get(memberKey(table, rowId));
    if (
      !this.#placing ||
      row === undefined ||
      written === undefined ||
      written.cells.size === 0 ||
      !this.installation.roomed(table)
    )
      return undefined;
    const room = this.installation.room(table, rowId, row);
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
    return this.#rows.get(memberKey(table, id)) ?? this.inserted.get(id) ?? undefined;
  }

  /** {@link SupersededLaw} */
  get seen(): ReadonlySet<string> {
    return this.#read;
  }

  /** {@link SupersededLaw} */
  watch(): void {
    this.#watched ??= new Watched();
  }

  /** {@link SupersededLaw} */
  get fields(): ReadonlySet<string> {
    return this.#watched?.fields ?? new Set();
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
    const key = memberKey(table, id);
    let written = this.#cells.get(key);
    if (written === undefined) {
      written = { cells: new Set<string>(), stored };
      this.#cells.set(key, written);
    }
    for (const field of fields) if (!field.startsWith("_")) written.cells.add(field);
  }

  /** {@link Accessors} */
  #tracked(
    key: string,
    declared: ReadonlyMap<string, unknown> | undefined,
    row: GenericDocument,
  ): GenericDocument {
    if (declared === undefined || this.#sealed) return row;
    const accessors = new Map<string, unknown>();
    this.#objects.set(row, { key, accessors });
    for (const top of new Set([...declared.keys()].map(root))) {
      if (!Object.hasOwn(row, top)) continue;
      const held = row[top];
      const get = () => {
        this.#note(key, top);
        return held;
      };
      accessors.set(top, get);
      Object.defineProperty(row, top, {
        enumerable: true,
        configurable: true,
        get,
        set: (value: GenericDocument[string]) => {
          Object.defineProperty(row, top, {
            value,
            writable: true,
            enumerable: true,
            configurable: true,
          });
        },
      });
    }
    return row;
  }

  #note(key: string, top: string): void {
    if (!this.#sealed) this.#returned.read(key, top);
  }

  /** {@link Wrote} */
  answer(result: unknown): unknown {
    this.#sealed = true;
    return this.#returned.wrote(result, (row, top) => {
      const tracked = this.#objects.get(row);
      return tracked && { name: tracked.key, get: tracked.accessors.get(top) };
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
      this.#snapshot.clear();
      this.#unstamped.clear();
      this.inserted.clear();
    } else
      for (const { table, rowId } of rows) {
        this.#rows.delete(memberKey(table, rowId));
        this.#snapshot.delete(memberKey(table, rowId));
        this.#unstamped.delete(memberKey(table, rowId));
        this.inserted.delete(rowId);
      }
  }

  /** {@link Written} */
  async changes(digests: Digests): Promise<Change[]> {
    const changes = [];
    for (const { table, id, inserted } of this.ledger.rows()) {
      const known = this.inserted.get(id) ?? (await this.known(table, id));
      const stood = known === null ? null : this.#unstood(table, id, known);
      const current = stood === null ? null : Capture.bare(stood);
      if (
        current === null
          ? inserted
          : !inserted &&
            (this.#read.has(memberKey(table, id)) || !this.replaced.has(memberKey(table, id)))
      )
        continue;
      const change = digests.change(
        this.installation,
        table,
        id,
        current,
        inserted,
        stood === null ? {} : Embedded.inline({ refs: Embedded.decode(stood).refs }),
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
    const row = memberKey(table, id);
    const restoring = this.#restoring.delete(row);
    const declared = this.installation.mergeFields.get(table);
    if (!declared) return;
    for (const [field, definition] of declared) {
      if (Veiled.decode(value[field]) !== undefined) continue;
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
      if (restoring) this.#restores.add(`${row}\u0000${field}`);
      else this.#restores.delete(`${row}\u0000${field}`);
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
