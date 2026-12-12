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
import { EMBEDDED } from "../schema/table";
import { root } from "../schema/disclosure";
import { ProjectedQuery } from "./hosted";
import { DocumentSize } from "../lib/size";
import { TableNumber } from "../lib/table";
import { Lineages } from "./lineage";
import { Lineage } from "../component/sequenced/lineage";
import { Reads } from "./reads";
import { Watched } from "./watched";
import type { Bases } from "./bases";
import type { Added, Gone } from "../../../../docs/spec/sync/keys.yaml";
import type { Installation } from "./installation";
import type { Boundary, Measured, Minted, QueryRow, Start } from "./query";
import { Bounds, type Keyring } from "./bounds";
import { Ledger } from "./ledger";
import type { Change, Digests } from "./digests";
import type { Seat } from "./batch";
import { Folds } from "./folds";
import { digest } from "../component/chunked/version";
import { Field } from "../component/chunked/field";
import { Meter } from "../component/meter";
import { LIMITS } from "../lib/limits";
import { Value } from "../client/value";
import { Schema } from "../sequence/schema";
import { Values } from "../sequence/values";
import { HeldKind } from "./held";
import { Turn } from "./turn";
import { Budget } from "./budget";
import type { Views } from "./views";
import type {
  Born,
  Collected,
  Deferred,
  Faithful,
  Fence,
  Inserted,
  Prepared,
  Reads as Needed,
  Removed,
  Rendered,
  Snapshot,
} from "../../../../docs/spec/fields/log.yaml";
import type { Accessors, Capability, Returned } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Ranked, Superseded as SupersededLaw } from "../../../../docs/spec/sync/peers.yaml";
import type { Assigned } from "../../../../docs/spec/fields/merge.yaml";
import type { Written } from "../../../../docs/spec/mutations/settlement.yaml";
import type { Answered } from "../../../../docs/spec/sync/push.yaml";
import type { Deployment, Owned } from "../../../../docs/spec/mutations/replay.yaml";
import type { Seated } from "../../../../docs/spec/mutations/nested.yaml";
import type { Grown } from "../../../../docs/spec/queries/pagination.yaml";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Stands } from "./stands";
import type { Miss } from "./missed";

export type HostedReader = GenericDatabaseReader<GenericDataModel>;
export type HostedWriter = GenericDatabaseWriter<GenericDataModel>;
// Convex does not export its `PatchValue`; this is its definition.
export type PatchValue<T> = { [P in keyof T]?: undefined extends T[P] ? T[P] | undefined : T[P] };

export function memberKey(table: string, rowId: string): string {
  return `${table}\u0000${rowId}`;
}

/** {@link Rendered} */
export class Capture implements HostedWriter {
  private readonly real: HostedReader;
  private readonly tables: ReadonlySet<string>;
  /** {@link Deployment}: the tables only the deployment holds, which a mutation reaches as Convex does. */
  readonly #hosted: ReadonlySet<string>;
  /** What a mutation wrote through this capture. */
  readonly ledger = new Ledger(async (table, id, field) => {
    const row = await this.known(table, id);
    return (row === null ? undefined : fieldValue(row, field)) ?? null;
  });
  /** What a read of each field held as chunks answers in a device's record: `render(S)`, by row. */
  readonly #heads = new Map<string, Map<string, ConvexValue>>();
  /** {@link Seated}: the held fields a nested call answered it wrote, by row and field, which the
   * run reads from their row from then on, no head nor stand answering them. */
  readonly #forgotten = new Set<string>();
  /** {@link Seated}: the held fields the record names whose head a seat wrote to their row. */
  readonly #lifted = new Set<string>();
  /** {@link Born}: the held fields the record names of rows a record of its call inserted, by row
   * and field, which the run stores as it closes as it stores those of rows it inserted. */
  readonly #born = new Set<string>();
  /** What a read of each field held as chunks the record does not name answers, its run's. */
  #stands: { readonly stands: Stands; readonly rows: ReadonlySet<string> } | undefined;
  /** {@link Needed}: for a record replayed alone by need, the tables a field named before it
   * lives in and the rows it was handed besides its own; and each row of those tables it read
   * outside them, its miss. */
  #need: { readonly tables: ReadonlySet<string>; readonly rows: ReadonlySet<string> } | undefined;
  readonly #missed = new Map<string, Miss>();
  /** {@link Seated}: what each field a seat wrote held before the first seat of it, by row. */
  readonly #before = new Map<string, Map<string, ConvexValue | undefined>>();
  /** {@link Removed}: what each held field held before the run's first write moved its key, by
   * row: that write takes or states the key in the row at once. */
  readonly #keyed = new Map<string, Map<string, ConvexValue | undefined>>();
  /** The fields `store` wrote, by row and field. */
  readonly #stored = new Set<string>();
  /** {@link Seated}: the seats `leave` left for the call's hold, by row and field. */
  readonly #left = new Set<string>();
  /** The last value of each held field digested, by row and field, with its digest. */
  readonly #digests = new Map<string, { readonly value: unknown; readonly digest: string }>();
  /** {@link Collected}, {@link Gone} */
  readonly dropped: { table: string; rowId: string; fields: string[] }[] = [];
  /** The rows nested queries read, each disclosed by its own handler, by id. */
  private readonly nested = new Map<string, QueryRow>();
  /** {@link Fence}: every row the handler was handed by a read. */
  readonly #handed = new Set<string>();
  /** {@link Deferred} */
  readonly #transaction = new Set<string>();
  /**
   * Every row the query or a nested one read, in the order it was first read: as the query read
   * it, or else as `nested` holds it. Keyed by id alone: a hosted id names its table's number, so
   * no two tables' rows share one.
   */
  readonly #members = new Map<string, QueryRow>();
  /** The rows a mutation's handler read, by row ({@link Written}). */
  readonly #read = new Set<string>();
  /** The rows a mutation's handler replaced, by row ({@link Written}). */
  readonly #replaced = new Set<string>();
  /** The top plain fields each row's writes named, by row ({@link Ranked}). */
  readonly #cells = new Map<string, Set<string>>();
  /** {@link SupersededLaw}: what a mutation's run read of its room rows: each field accessed,
   * present or not, an index or filter field of a range that met the row, every field of a row
   * whose keys it listed, every access counted until the run is sealed. */
  readonly #watched = new Watched();
  /** {@link Patch}: the rows a restore is writing back, whose next write is the restore's own. */
  readonly #restoring = new Set<string>();
  /** {@link Patch}: the held fields a restore wrote last, by row and field. */
  readonly #restores = new Set<string>();
  /** Whether the run wrote a membership row to name another user or audience ({@link Added}). */
  #moved = false;
  /** The top fields of each row, by id, the handler or its result read ({@link Accessors}). */
  readonly #touched = new Map<string, Set<string>>();
  #sealed = false;
  readonly #rows = new Map<string, GenericDocument | null>();
  /**
   * Each row this capture inserted while its insert is the last write to it, as the insert wrote
   * it (a field it held `undefined` stores none), its system fields aside, which its settlement answers it by without reading it
   * ({@link Answered}), by its hosted id, which names no row of another table.
   */
  readonly #inserted = new Map<string, GenericDocument>();
  /** The rows `#rows` holds as the snapshot read them, outside the transaction's read set. */
  readonly #snapshot = new Set<string>();
  readonly lineages: Lineages;
  /** What a captured query's reads depend on, for the pages that hold it. */
  readonly reads: Reads | undefined;
  /**
   * The documents and bytes the run's paginated read yielded, and a search's hits, each a read
   * range of its own to Convex, which count toward Convex's limits alone, never a page's own
   * (`PAGE_LIMITS`), as on the device (`Meter::paged`).
   */
  paged = { documentsRead: 0, bytesRead: 0, databaseQueries: 0 };
  /** The boundary the run's first paginated read without a cursor starts past, until it does,
   * then the hosted cursor it resolved to. */
  #seek:
    | { kind: "idle" }
    | { kind: "asked"; boundary: Boundary }
    | { kind: "started"; start: Start };
  /** The boundary a page's end is pinned past, whose rows the run's paginated read counts, until
   * it does, then what it counted up to that boundary. */
  #measure:
    | { kind: "idle" }
    | { kind: "asked"; boundary: Boundary }
    | { kind: "measured"; measured: Measured };
  /** {@link Grown} */
  readonly room: number | undefined;
  readonly tails: boolean;
  bounds: Bounds;
  minted: Minted[] = [];
  /**
   * Whether the run spent its call's one Convex `paginate` (a search, which no index range seeks):
   * the call runs no other page after it.
   */
  #journaled = false;

  seek(): Boundary | undefined {
    if (this.#seek.kind !== "asked") return undefined;
    const { boundary } = this.#seek;
    this.#seek = { kind: "idle" };
    return boundary;
  }

  start(start: Start): void {
    this.#seek = { kind: "started", start };
  }

  get started(): Start | undefined {
    return this.#seek.kind === "started" ? this.#seek.start : undefined;
  }

  measure(): Boundary | undefined {
    if (this.#measure.kind !== "asked") return undefined;
    const { boundary } = this.#measure;
    this.#measure = { kind: "idle" };
    return boundary;
  }

  count(measured: Measured): void {
    this.#measure = { kind: "measured", measured };
  }

  get measured(): Measured | undefined {
    return this.#measure.kind === "measured" ? this.#measure.measured : undefined;
  }

  journal(): void {
    this.#journaled = true;
  }

  get journaled(): boolean {
    return this.#journaled;
  }

  /** Whether the run read a page, itself or through a query it called. */
  #paged = false;
  /** What the run's transaction has spent and may still spend. */
  readonly meter: Meter;
  readonly turn = new Turn();
  constructor(
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "db" | "runQuery" | "meta">,
    private readonly installation: Installation,
    private readonly source: Bases | undefined,
    private readonly writes?: HostedWriter,
    /** Whether a query's run records its paginated read: a page's run does. */
    paging = false,
    keys?: Keyring,
    /** A hosted run's reads of its held fields ({@link Views}). */
    readonly views?: Views,
    asked: {
      boundary?: Boundary;
      measure?: Boundary;
      room?: number;
      tails: boolean;
    } = { tails: false },
  ) {
    this.#seek =
      asked.boundary === undefined ? { kind: "idle" } : { kind: "asked", boundary: asked.boundary };
    this.#measure =
      asked.measure === undefined ? { kind: "idle" } : { kind: "asked", boundary: asked.measure };
    this.room = asked.room;
    this.tails = asked.tails;
    this.real = ctx.db;
    this.meter = new Meter(ctx);
    this.bounds = new Bounds(ctx, installation.component.rows.span, keys);
    this.lineages = new Lineages(ctx, installation);
    this.tables = new Set([...installation.tableNames, ...installation.remoteTables]);
    this.#hosted = new Set(writes === undefined ? [] : installation.remoteTables);
    this.reads = paging && writes === undefined ? new Reads(installation.indexes) : undefined;
  }

  async walk(table: string): Promise<Budget> {
    const fields = [...(this.installation.mergeFields.get(table)?.keys() ?? [])];
    return await Budget.open(this.meter, this.room, fields, this.tails);
  }

  get placements(): Installation["placements"] {
    return this.installation.placements;
  }

  get system(): HostedReader["system"] {
    return this.real.system;
  }

  get vars(): HostedWriter["vars"] {
    return this.writer().vars;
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
    if (this.#hosted.has(table)) return await this.turn.after(() => this.real.get(table, id));
    ensureReplicatedTable(this.installation.tableNames, table);
    return await this.turn.after(async () => await this.#held(table, await this.row(table, id)));
  }

  query(table: string): ProjectedQuery | ReturnType<HostedReader["query"]> {
    if (this.#hosted.has(table)) return this.real.query(table);
    ensureReplicatedTable(this.installation.tableNames, table);
    return new ProjectedQuery(this, table, this.real.query(table), () => this.real.query(table));
  }

  /**
   * The length of the id the deployment will give a row of `table` `shortest` bytes long with the
   * shortest id, its table number's. Only a row whose size lies between what the shortest and the
   * longest id make of it depends on which, so only that row asks; every other answer is the same.
   */
  private idLength(table: string, shortest: number): number {
    const longest = shortest - LIMITS.shortestId + LIMITS.longestId;
    if (DocumentSize.refusal(shortest) !== undefined || DocumentSize.refusal(longest) === undefined)
      return LIMITS.shortestId;
    const number = this.lineages.number(table);
    return number === undefined ? LIMITS.shortestId : new TableNumber(number).length;
  }

  async insert<T extends string>(table: T, handed: GenericDocument): Promise<GenericId<T>> {
    if (this.#hosted.has(table))
      return await this.turn.after(() => this.writer().insert(table, handed));
    ensureReplicatedTable(this.installation.tableNames, table);
    const declared = this.installation.mergeFields.get(table);
    const value = Capture.#unversioned(declared, owned(handed));
    if (declared !== undefined)
      for (const field of declared.keys()) {
        const held = fieldValue(value, field);
        if (held !== undefined) assignField(value, field, await this.#named(table, field, held));
      }
    bounded(value, (shortest) => this.idLength(table, shortest));
    const id = await this.turn.after(() => this.writer().insert(table, value));
    this.#inserted.set(id, value);
    this.#cell(table, id, Object.keys(value));
    this.ledger.insert(table, id);
    if (declared !== undefined) this.recordInitialMerge(declared, table, id, value);
    return id;
  }

  /** {@link Assigned}: `value` of `field` in a row the run inserts, a held field's items its
   * first state names, so the row holds the `_id`s its commit assigns, as a device's insert of it
   * holds them. */
  async #named(table: string, field: string, value: ConvexValue): Promise<ConvexValue> {
    const kind = HeldKind.decode(this.installation.kinds.get(table)?.get(field));
    return kind === undefined ? value : await Field.named(kind, value);
  }

  async patch(
    tableOrId: string,
    idOrValue: GenericId<string> | PatchValue<GenericDocument>,
    maybeValue?: PatchValue<GenericDocument>,
  ): Promise<void> {
    await this.turn.after(() => this.#patch(tableOrId, idOrValue, maybeValue));
  }

  async #patch(
    tableOrId: string,
    idOrValue: GenericId<string> | PatchValue<GenericDocument>,
    maybeValue?: PatchValue<GenericDocument>,
  ): Promise<void> {
    const [table, id, value] = this.write(tableOrId, idOrValue, maybeValue);
    if (this.#hosted.has(table)) return await this.writer().patch(table, id, value);
    this.collaborative(table, id, value, false);
    const merged = this.installation.mergeFields.get(table);
    const current = await this.row(table, id);
    const presence = this.#presence(table, value, false, current);
    this.#unkeyed(table, id, current, presence);
    if (presence.size === 0 && Object.keys(value).every((field) => merged?.has(field) === true)) {
      if (current === null)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `Update on nonexistent document ID ${id}`);
      this.ledger.track(table, id, false);
      return;
    }
    this.ledger.track(table, id, true, false);
    const plain = this.plainValue(table, value);
    this.#cell(table, id, Object.keys(plain));
    this.#keep(table, plain, current, (field) => Object.hasOwn(plain, root(field)));
    for (const [field, held] of presence) assignField(plain, field, held);
    const patched: GenericDocument = { ...current };
    for (const [field, held] of Object.entries(plain))
      if (held === undefined) delete patched[field];
      else patched[field] = held;
    if (this.#changes(table, id, current, patched)) this.ledger.track(table, id, true, true);
    bounded(
      this.#headed(table, id, patched, (field) => Object.hasOwn(plain, root(field))),
      id.length,
    );
    this.#move(table, current, patched);
    await this.writer().patch(table, id, plain);
    this.#wrote(table, id, current === null ? undefined : patched);
  }

  /**
   * {@link Fence}: whether a plain write leaving row `id` as `next` changes it: Convex's `patch`
   * and `replace` write nothing where the document they leave equals the one the transaction
   * holds (convex-backend `database/src/transaction.rs`, `patch_inner`, `replace_inner`), so only
   * a row read in the transaction, which `current` is, answers that it does not.
   */
  #changes(
    table: string,
    id: string,
    current: GenericDocument | null,
    next: GenericDocument,
  ): boolean {
    return (
      current === null || this.#snapshot.has(memberKey(table, id)) || !Value.equal(current, next)
    );
  }

  /**
   * Keeps the row a write left, as Convex now holds it, so no later read of this transaction (the
   * settlement's) reads it again; a row whose stored form is unknown is read again.
   */
  #wrote(table: string, id: string, row: GenericDocument | null | undefined): void {
    const key = memberKey(table, id);
    this.#snapshot.delete(key);
    this.#inserted.delete(id);
    if (row === undefined) this.#rows.delete(key);
    else this.#rows.set(key, row);
  }

  #keep(
    table: string,
    plain: Record<string, unknown>,
    current: GenericDocument | null,
    named: (field: string) => boolean,
  ): void {
    if (current === null) return;
    const merged = this.installation.mergeFields.get(table);
    if (merged === undefined) return;
    for (const field of merged.keys()) {
      if (!named(field)) continue;
      const held = fieldValue(current, field);
      if (held !== undefined) assignField(plain, field, held);
    }
    if (!named(EMBEDDED)) return;
    if (Object.hasOwn(current, EMBEDDED)) plain[EMBEDDED] = current[EMBEDDED];
    else Reflect.deleteProperty(plain, EMBEDDED);
  }

  async replace(
    tableOrId: string,
    idOrValue: GenericId<string> | GenericDocument,
    maybeValue?: GenericDocument,
  ): Promise<void> {
    await this.turn.after(() => this.#replace(tableOrId, idOrValue, maybeValue));
  }

  async #replace(
    tableOrId: string,
    idOrValue: GenericId<string> | GenericDocument,
    maybeValue?: GenericDocument,
  ): Promise<void> {
    const [table, id, value] = this.write(tableOrId, idOrValue, maybeValue);
    if (this.#hosted.has(table)) return await this.writer().replace(table, id, value);
    this.collaborative(table, id, value, true);
    this.ledger.track(table, id, true, false);
    this.#replaced.add(memberKey(table, id));
    const next: GenericDocument = this.plainValue(table, value);
    this.#cell(table, id, Object.keys(next));
    const current = await this.row(table, id);
    const presence = this.#presence(table, value, true, current);
    this.#unkeyed(table, id, current, presence);
    this.#keep(table, next, current, (field) => !presence.has(field));
    for (const [field, held] of presence) if (held !== undefined) assignField(next, field, held);
    if (
      this.#changes(
        table,
        id,
        current,
        current === null
          ? next
          : { ...next, _id: current._id, _creationTime: current._creationTime },
      )
    )
      this.ledger.track(table, id, true, true);
    bounded(
      this.#headed(
        table,
        id,
        next,
        (field) => presence.has(field) || !Object.hasOwn(next, root(field)),
      ),
      id.length,
    );
    this.#move(table, current, next);
    await this.writer().replace(table, id, next);
    this.#wrote(
      table,
      id,
      current === null
        ? undefined
        : { ...next, _id: current._id, _creationTime: current._creationTime },
    );
  }

  async delete(tableOrId: string, maybeId?: GenericId<string>): Promise<void> {
    await this.turn.after(() => this.#delete(tableOrId, maybeId));
  }

  async #delete(tableOrId: string, maybeId?: GenericId<string>): Promise<void> {
    const [table, id] = maybeId === undefined ? this.located(tableOrId) : [tableOrId, maybeId];
    if (this.#hosted.has(table)) return await this.writer().delete(table, id);
    this.ledger.track(table, id, true);
    this.ledger.drop(table, id);
    await this.writer().delete(table, id);
    this.#wrote(table, id, null);
    const fields = this.installation.kinds.get(table);
    if (fields !== undefined || this.installation.audienced.has(table))
      this.dropped.push({
        table,
        rowId: id,
        fields: [...(fields?.keys() ?? [])].map((field) => Lineage.ref(table, id, field)),
      });
  }

  /**
   * {@link Rendered}: stores each of `writes` as its push rendered it, one patch a row of the fields
   * whose value differs from what the row holds ({@link Seated}).
   */
  async render(writes: readonly Render[]): Promise<void> {
    const rows: Rows = new Map();
    const compared = new Map<string, Compared>();
    for (const { table, rowId, field, value, compared: known } of writes) {
      const id = this.real.normalizeId(table, rowId);
      if (id === null) continue;
      const at = `${memberKey(table, id)}\u0000${field}`;
      this.#stored.add(at);
      this.#stands?.stands.take(table, id, field);
      fieldsOf(rows, table, id).set(field, value);
      if (known === undefined) compared.delete(at);
      else compared.set(at, known);
    }
    await this.#put(rows, false, compared);
  }

  /**
   * One patch of each row of `rows`, of the top fields whose value differs from what the row
   * holds, none where nothing differs; first keeping, when `holding`, what each field held. The
   * rows are read in one turn, which Convex batches into one round trip, before any is patched.
   */
  async #put(
    rows: Rows,
    holding: boolean,
    compared: ReadonlyMap<string, Compared> = new Map(),
    stood: ReadonlySet<string> = new Set(),
  ): Promise<number> {
    const located = [...rows.values()].map(({ table, id, fields }) => ({
      table,
      fields,
      id: this.real.normalizeId(table, id),
    }));
    const read = await Promise.all(
      located.map(async ({ table, id }) => (id === null ? null : await this.row(table, id))),
    );
    let put = 0;
    for (const [at, { table, id, fields }] of located.entries()) {
      const current = read[at] ?? null;
      if (id === null || current === null) continue;
      const key = memberKey(table, id);
      const held = this.#before.get(key) ?? new Map<string, ConvexValue | undefined>();
      const own = [...fields.keys()].some((field) => !stood.has(`${key}\u0000${field}`));
      if (holding && own) this.#before.set(key, held);
      const stored: GenericDocument = { ...current };
      const tops = new Set<string>();
      for (const [field, value] of fields) {
        const before = fieldValue(current, field);
        const seat = stood.has(`${key}\u0000${field}`);
        if (holding && !seat && !held.has(field)) {
          const run = this.#stands?.stands.take(table, id, field);
          held.set(field, run === undefined ? before : run.before);
        }
        const known = compared.get(`${key}\u0000${field}`);
        if (
          known !== undefined && known.held === before
            ? known.unmoved
            : Value.equal(before ?? null, value ?? null)
        )
          continue;
        if (holding && seat) this.#stands?.stands.seat(table, id, field, before, value);
        assignField(stored, field, value === undefined ? DELETE_FIELD : value);
        tops.add(root(field));
      }
      if (tops.size === 0) continue;
      bounded(stored, id.length);
      await this.writer().patch(
        table,
        id,
        Object.fromEntries([...tops].map((top) => [top, stored[top]])),
      );
      this.#wrote(table, id, stored);
      put++;
    }
    return put;
  }

  /**
   * {@link Seated}, {@link Inserted}: writes each value the run holds that its row does not (of the
   * rows it inserted and the held fields of rows its call inserted alone when `inserted`), and each
   * of `views`, one patch a row, first keeping what each field it writes held.
   */
  async seat(
    views: readonly {
      table: string;
      rowId: string;
      field: string;
      value: ConvexValue | undefined;
    }[] = [],
    inserted = false,
  ): Promise<number> {
    const rows: Rows = new Map();
    for (const { table, rowId, field, value } of views)
      fieldsOf(rows, table, rowId).set(field, value);
    for (const { table, id, fields } of this.ledger.unseated(inserted, this.#born))
      for (const { field, value } of fields)
        fieldsOf(rows, table, id).set(
          field,
          value === null || value === undefined || !this.ledger.inserted(id)
            ? (value ?? undefined)
            : await this.#named(table, field, value),
        );
    for (const { table, id } of rows.values()) this.ledger.seated(table, id);
    const stood = inserted ? new Set<string>() : this.#stood(rows);
    const put = await this.#put(rows, true, new Map(), stood);
    return inserted ? put : put + (await this.#lift());
  }

  /**
   * {@link Seated}: each held field the record does not name that its reads answer from a stand,
   * other than its row holds it, which a nested call reads from the row: seated once for the run,
   * which stores it back once its records ran, and read from its row from then on. Answers the
   * fields `rows` gained, by row and field.
   */
  #stood(rows: Rows): Set<string> {
    const out = new Set<string>();
    const stands = this.#stands;
    if (stands === undefined) return out;
    for (const { table, rowId, fields } of stands.stands.read(stands.rows)) {
      const key = memberKey(table, rowId);
      const heads = this.#heads.get(key);
      const seats = stands.stands.seats(table, rowId);
      for (const [field, read] of fields) {
        const at = `${key}\u0000${field}`;
        if (this.#forgotten.has(at) || heads?.has(field) === true) continue;
        if (this.ledger.has(table, rowId, field)) continue;
        const seat = seats?.get(field);
        if (seat !== undefined && Value.equal(seat.value ?? null, read)) continue;
        fieldsOf(rows, table, rowId).set(field, read);
        out.add(at);
        this.#forgotten.add(at);
      }
    }
    return out;
  }

  /**
   * {@link Seated}: seats each held field the record names whose head its row does not hold and
   * the run did not write, then reads it from its row. Its push stores the field's head once the
   * record is judged, so nothing keeps what the row held to store back.
   */
  async #lift(): Promise<number> {
    const rows: Rows = new Map();
    for (const [key, fields] of this.#heads) {
      const [table = "", rowId = ""] = key.split("\u0000");
      for (const [field, read] of fields) {
        if (this.ledger.has(table, rowId, field)) continue;
        fieldsOf(rows, table, rowId).set(field, read);
        this.#lifted.add(`${key}\u0000${field}`);
        this.#stands?.stands.take(table, rowId, field);
        fields.delete(field);
      }
      if (fields.size === 0) this.#heads.delete(key);
    }
    return rows.size === 0 ? 0 : await this.#put(rows, false);
  }

  /**
   * {@link Seated}: what each field a nested call seated first held, as it answers it; and the
   * caller's taking it up, its own first seat of a field standing.
   */
  get held(): Array<{ table: string; rowId: string; field: string; value?: ConvexValue }> {
    return [...this.#before].flatMap(([key, fields]) => {
      const [table = "", rowId = ""] = key.split("\u0000");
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
      const fields = this.#before.get(key) ?? new Map<string, ConvexValue | undefined>();
      this.#before.set(key, fields);
      if (fields.has(field)) continue;
      const run = this.#stands?.stands.take(table, rowId, field);
      fields.set(field, run === undefined ? value : run.before);
    }
  }

  /**
   * Whether the run inserted or deleted a row of any of `tables`, or wrote one to name another
   * user or audience than it held ({@link Added}).
   */
  touches(tables: ReadonlyMap<string, unknown>): boolean {
    if (this.#moved) return true;
    for (const { table, inserted, deleted } of this.ledger.rows())
      if ((inserted || deleted) && tables.has(table)) return true;
    return false;
  }

  /** Notes a membership row `current` the run wrote as `next`, if it names another user or audience. */
  #move(table: string, current: GenericDocument | null, next: GenericDocument): void {
    const readers = this.installation.memberships.get(table);
    if (readers === undefined || current === null) return;
    this.#moved ||= [readers.field, readers.audience].some(
      (field) => !Object.is(current[field], next[field]),
    );
  }

  /**
   * {@link Seated}: stores back what each field a seat wrote and no verdict stored held, for a row
   * the run did not insert and a field no record of its call inserted the row of ({@link Born}:
   * that row is the field's value, which no verdict stores), answering how many it stored.
   */
  async unseat(): Promise<number> {
    const inserted = this.#made;
    const rows: Rows = new Map();
    for (const [key, fields] of this.#before) {
      if (inserted.has(key)) continue;
      const [table = "", rowId = ""] = key.split("\u0000");
      for (const [field, value] of fields) {
        const at = `${key}\u0000${field}`;
        if (!this.#stored.has(at) && !this.#born.has(at) && !this.#left.has(at))
          fieldsOf(rows, table, rowId).set(field, value);
      }
    }
    return await this.#put(rows, false);
  }

  get #made(): Set<string> {
    return new Set(
      [...this.ledger.rows()].flatMap(({ table, id, inserted: made }) =>
        made ? [memberKey(table, id)] : [],
      ),
    );
  }

  /**
   * {@link Seated}: of the held fields `heads` names, each seat of a row the run did not insert
   * that still holds a value: left for the call's own write of its row to store over, never stored
   * back by {@link Capture.unseat}.
   */
  leave(heads: readonly { table: string; rowId: string; name: string }[]): void {
    const inserted = this.#made;
    for (const { table, rowId, name } of heads) {
      const key = memberKey(table, rowId);
      const at = `${key}\u0000${name}`;
      const held = this.#before.get(key);
      const current = this.#rows.get(key);
      if (
        inserted.has(key) ||
        this.#born.has(at) ||
        this.#stored.has(at) ||
        held === undefined ||
        current === undefined ||
        current === null
      )
        continue;
      const before = held.get(name);
      if (before === undefined || current[name] === undefined) continue;
      this.#left.add(at);
      this.#stands?.stands.leave(table, rowId, name, before);
    }
  }

  /** `value`'s digest as `table`'s row `rowId` holds it in `name`, hashed once while the field
   * holds that same value: a record's judge and its seat digest what the run left once. */
  digest(table: string, rowId: string, name: string, value: unknown): string {
    const at = `${memberKey(table, rowId)}\u0000${name}`;
    const held = this.#digests.get(at);
    if (held !== undefined && held.value === value) return held.digest;
    const hashed = digest(value);
    this.#digests.set(at, { value, digest: hashed });
    return hashed;
  }

  /** {@link Seated}: each seat {@link Capture.leave} left, by row and field, with its row as the
   * run leaves it once it stored back the rest. */
  get seats(): Map<string, Seat> {
    const out = new Map<string, Seat>();
    for (const at of this.#left) {
      const [table = "", rowId = "", name = ""] = at.split("\u0000");
      const held = this.#rows.get(memberKey(table, rowId));
      const current =
        held === undefined || held === null ? held : this.#unstood(table, rowId, held);
      const value: unknown = current?.[name];
      if (current === undefined || current === null || value === undefined) continue;
      out.set(at, {
        digest: this.digest(table, rowId, name, value),
        rest: Folds.rest(current, name),
        ...(current[EMBEDDED] === undefined ? {} : { entries: current[EMBEDDED] }),
        bytes: DocumentSize.value(current),
      });
    }
    return out;
  }

  /** {@link Snapshot} */
  async again(rows: readonly { table: string; rowId: string }[]): Promise<void> {
    this.source?.enter();
    for (const { table, rowId } of rows) {
      const key = memberKey(table, rowId);
      if (this.#rows.has(key) && !this.#snapshot.has(key)) continue;
      const id = this.real.normalizeId(table, rowId);
      this.#rows.set(key, id === null ? null : await this.real.get(table, id));
      this.#snapshot.delete(key);
      this.#transaction.add(key);
    }
  }

  /** The fields held as chunks this record does not name read as `stands` holds them, for a record
   * naming `rows`: every field of its rows, and elsewhere the fields a record of the call named;
   * any other reads as stored ({@link Prepared}). */
  stand(stands: Stands, rows: ReadonlySet<string>): void {
    this.#stands = { stands, rows };
  }

  /** {@link Needed}: a read of a row of `tables` outside `rows`, the rows `stand` names and those
   * this record inserted is a miss: it reads as the row holds it, and the record's replay throws
   * once its handler returns. */
  need(tables: ReadonlySet<string>, rows: ReadonlySet<string>): void {
    this.#need = { tables, rows };
  }

  /** Each row this record read outside the rows it was handed ({@link Needed}). */
  get missed(): readonly Miss[] {
    return [...this.#missed.values()];
  }

  #miss(table: string, rowId: string, key: string): void {
    const need = this.#need;
    if (
      need === undefined ||
      !need.tables.has(table) ||
      need.rows.has(key) ||
      this.#stands?.rows.has(key) === true ||
      this.ledger.place(rowId) !== undefined
    )
      return;
    this.#missed.set(key, { table, rowId });
  }

  /** {@link Patch}: a restore is writing the row back, its next write of the row its own. */
  restore(table: string, rowId: string): void {
    this.#restoring.add(memberKey(table, rowId));
  }

  /** {@link Patch}: whether a restore wrote the field last, the run or a nested call of it. */
  restored(table: string, rowId: string, name: string): boolean {
    return this.#restores.has(`${memberKey(table, rowId)}\u0000${name}`);
  }

  /** {@link Patch}: the fields a restore wrote last, which a nested call answers its caller. */
  get restores(): Array<{ table: string; rowId: string; field: string }> {
    return [...this.#restores].map((at) => {
      const [table = "", rowId = "", field = ""] = at.split("\u0000");
      return { table, rowId, field };
    });
  }

  /** {@link Patch}: a nested call wrote `fields`, a restore of it `restored` of them last. */
  took(
    fields: readonly { table: string; rowId: string; field: string }[],
    restored: readonly { table: string; rowId: string; field: string }[],
  ): void {
    for (const { table, rowId, field } of fields)
      this.#restores.delete(`${memberKey(table, rowId)}\u0000${field}`);
    for (const { table, rowId, field } of restored)
      this.#restores.add(`${memberKey(table, rowId)}\u0000${field}`);
  }

  /** What `stand` holds of a row's fields for this record. */
  stood(table: string, rowId: string): ReadonlyMap<string, ConvexValue> | undefined {
    return this.#stands?.stands.get(table, rowId, this.#stands.rows);
  }

  /** A field held as chunks reads `read` in this record; `born` where a record of the call
   * inserted its row. */
  head(table: string, rowId: string, field: string, read: ConvexValue, born = false): void {
    const key = memberKey(table, rowId);
    const held = this.#heads.get(key) ?? new Map<string, ConvexValue>();
    held.set(field, read);
    this.#heads.set(key, held);
    if (born) this.#born.add(`${key}\u0000${field}`);
  }

  /** {@link Snapshot}: `row` as the run holds it, each held field an earlier record of the run left
   * and `written` does not name in its value, which the run's push writes into the row. */
  #headed(
    table: string,
    id: string,
    row: GenericDocument,
    written: (field: string) => boolean,
  ): GenericDocument {
    const heads = this.#heads.get(memberKey(table, id));
    if (heads === undefined) return row;
    const sized: GenericDocument = { ...row };
    for (const [field, read] of heads) if (!written(field)) assignField(sized, field, read);
    return sized;
  }

  /** A held field of a row a record of the call inserted: the row holds what the run wrote. */
  bear(table: string, rowId: string, field: string): void {
    this.#born.add(`${memberKey(table, rowId)}\u0000${field}`);
  }

  /** {@link Seated}: whether a seat wrote the record's head of the field to its row. */
  lifted(table: string, rowId: string, field: string): boolean {
    return this.#lifted.has(`${memberKey(table, rowId)}\u0000${field}`);
  }

  /** {@link Seated}: the fields a nested call answered it wrote read from their row from now on. */
  forget(fields: readonly { table: string; rowId: string; field: string }[]): void {
    for (const { table, rowId, field } of fields) {
      const key = memberKey(table, rowId);
      this.#forgotten.add(`${key}\u0000${field}`);
      const held = this.#heads.get(key);
      held?.delete(field);
      if (held?.size === 0) this.#heads.delete(key);
    }
  }

  /** {@link Fence} */
  handed(table: string, rowId: string): boolean {
    return this.#handed.has(memberKey(table, rowId));
  }

  /** {@link Deferred} */
  transacted(table: string, rowId: string): boolean {
    const key = memberKey(table, rowId);
    return this.#transaction.has(key) || this.#before.has(key) || this.ledger.plain(rowId);
  }

  /** {@link Fence}: how many rows {@link fenced} names, counted as the run writes them. */
  get fences(): number {
    let rows = 0;
    for (const table of this.installation.mergeFields.keys()) rows += this.ledger.plainly(table);
    return rows;
  }

  /** {@link Fence} */
  fenced(): { table: string; rowId: string }[] {
    return [...this.ledger.rows()].flatMap(({ table, id, changed, inserted }) =>
      changed && !inserted && this.installation.mergeFields.has(table)
        ? [{ table, rowId: id }]
        : [],
    );
  }

  /** {@link Capture.page} */
  async paginated(
    read: () => Promise<PaginationResult<GenericDocument>>,
  ): Promise<PaginationResult<GenericDocument>> {
    if (this.writes === undefined) this.page();
    const page = await read();
    for (const row of page.page) {
      this.paged.documentsRead += 1;
      this.paged.bytesRead += DocumentSize.value(row);
      this.paged.databaseQueries += 1;
    }
    return page;
  }

  /**
   * Counts a page this query reads, its own or a nested query's: Convex runs one paginated read in
   * a query, a nested query sharing its caller's (`MultiplePaginatedDatabaseQueries`), and refuses
   * a second with its text, as the device does (`crates/kernel/src/handlers/query.rs`); a
   * mutation may read any number.
   */
  page(): void {
    if (this.#paged)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "This query function ran multiple paginated queries. Convex only supports a single paginated query in each query function.",
      );
    this.#paged = true;
  }

  /**
   * A hosted row by its string id, or `null` when the id is not one of the table's. A row the run
   * holds is held under the id the table gave it, so only an id it holds no row of is normalized.
   */
  async known(table: string, id: string): Promise<GenericDocument | null> {
    const held = this.#rows.get(memberKey(table, id));
    if (held !== undefined) return held;
    const found = this.real.normalizeId(table, id);
    return found === null ? null : this.row(table, found);
  }

  /** {@link Patch}: the record's rows of `pushed`, fields a restore wrote last, each applied at
   * its frontier, read in one view before their verdicts ask them. */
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

  #unkeyed(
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

  /** The row as the run found it ({@link Capture.base}), each held field whose key a write of the
   * run moved holding what it held before, which a hosted write of the field diffs from
   * ({@link Removed}). */
  async found(table: string, id: string): Promise<GenericDocument | null> {
    const row = await this.base(table, id);
    const key = memberKey(table, id);
    const moved = this.#keyed.get(key);
    if (row === null || moved === undefined) return row;
    const seated = this.#before.get(key);
    const out: GenericDocument = { ...row };
    for (const [field, value] of moved)
      if (seated?.has(field) !== true) assignField(out, field, value ?? DELETE_FIELD);
    return out;
  }

  /** The row as the run found it: each field a seat wrote holds what it held before ({@link Seated}). */
  async base(table: string, id: string): Promise<GenericDocument | null> {
    const row = await this.known(table, id);
    const held = this.#before.get(memberKey(table, id));
    if (row === null) return row;
    const unstood = this.#unstood(table, id, row);
    if (held === undefined) return unstood;
    const based: GenericDocument = { ...unstood };
    for (const [field, value] of held) assignField(based, field, value ?? DELETE_FIELD);
    return based;
  }

  /** {@link Seated}: `row` with each field the run seated, and no record of it took since, holding
   * what it held before the seat, as the run stores it back. */
  #unstood(table: string, id: string, row: GenericDocument): GenericDocument {
    const seats = this.#stands?.stands.seats(table, id);
    if (seats === undefined) return row;
    const out: GenericDocument = { ...row };
    for (const [field, { before }] of seats) assignField(out, field, before ?? DELETE_FIELD);
    return out;
  }

  /** `known`, projected as the function sees it. */
  async visible(table: string, id: string): Promise<GenericDocument | null> {
    return await this.#held(table, await this.known(table, id));
  }

  /** {@link Owned}: the row as the deployment holds it, read once per transaction until this capture writes it. */
  async row(table: string, id: GenericId<string>): Promise<GenericDocument | null> {
    const key = memberKey(table, id);
    const cached = this.#rows.get(key);
    if (cached !== undefined) return cached;
    const { row: current, stale } =
      this.source?.snapshots(table, id) === true
        ? await this.source.read(table, id)
        : { row: await this.real.get(table, id), stale: false };
    (stale ? this.#snapshot : this.#transaction).add(key);
    this.#rows.set(key, current);
    if (current !== null) this.lineages.learn(table, id);
    return current;
  }

  async #held(table: string, row: GenericDocument | null): Promise<GenericDocument | null> {
    return row === null ? null : ((await this.#projected(table, [row], false))[0] ?? null);
  }

  /** A row a query reached; `met`, the index and filter fields of the range that met it. */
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
    return await this.#projected(table, values, true, met);
  }

  /** The fields of `table`'s `index`, its key's order. */
  indexed(table: string, index: string): readonly string[] {
    return this.installation.indexes.get(table)?.get(index) ?? [];
  }

  /** `queried`: whether a query read `values` in the transaction ({@link Snapshot}). */
  async #projected(
    table: string,
    values: GenericDocument[],
    queried: boolean,
    met: readonly string[] = [],
  ): Promise<GenericDocument[]> {
    const roomed = this.installation.roomed(table);
    const declared = this.installation.mergeFields.get(table);
    if (declared === undefined && this.writes === undefined && this.reads === undefined)
      return queried ? values : values.map((value) => Value.clone(value));
    const out: GenericDocument[] = [];
    const mergeFields = declared === undefined ? [] : [...declared.keys()];
    const viewed =
      declared === undefined || this.views === undefined
        ? undefined
        : await this.views.read(table, values);
    for (const value of values) {
      const rowId = typeof value._id === "string" ? value._id : "";
      this.lineages.learn(table, rowId);
      // A row with no collaborative field is overlaid by nothing, so the read's own value serves.
      const row: GenericDocument = declared === undefined ? value : { ...value };
      if (declared !== undefined) {
        const key = memberKey(table, rowId);
        this.#miss(table, rowId, key);
        for (const [field, held] of Object.entries(
          (await this.source?.overlay(table, value)) ?? {},
        ))
          assignField(row, field, held ?? DELETE_FIELD);
        for (const [field, read] of viewed?.get(rowId) ?? []) assignField(row, field, read);
        for (const [field, read] of this.stood(table, rowId) ?? [])
          if (!this.#forgotten.has(`${key}\u0000${field}`)) assignField(row, field, read);
        for (const [field, read] of this.#heads.get(key) ?? []) assignField(row, field, read);
        for (const [field, written] of this.ledger.written(table, rowId))
          assignField(row, field, written === null ? DELETE_FIELD : written);
      }
      if (this.writes !== undefined) {
        const key = memberKey(table, rowId);
        this.#handed.add(key);
        if (queried) this.#transaction.add(key);
        if (queried && (!this.#rows.has(key) || this.#snapshot.has(key))) {
          this.#rows.set(key, value);
          this.#snapshot.delete(key);
        }
        this.#read.add(key);
        const handed = Capture.#unversioned(declared, Value.clone(row));
        out.push(roomed ? this.#watch(table, rowId, handed, met) : handed);
        continue;
      }
      const versions: unknown = declared === undefined ? undefined : row[EMBEDDED];
      Capture.#unversioned(declared, row);
      const captured: QueryRow = {
        table,
        rowId,
        fields: row,
        mergeFields,
      };
      if (versions !== undefined) captured.embedded = versions;
      this.#members.set(rowId, captured);
      // A handler may change what it reads in place: what it was handed is its own.
      out.push(this.#tracked(rowId, declared, Value.clone(row)));
    }
    return out;
  }

  /** A row as a handler reads it: without the version entries its settle writes. */
  static #unversioned(
    this: void,
    declared: ReadonlyMap<string, unknown> | undefined,
    row: GenericDocument,
  ): GenericDocument {
    if (declared !== undefined) Reflect.deleteProperty(row, EMBEDDED);
    return row;
  }

  /** Rows a nested replicated query read, joined to this capture's. */
  add(rows: QueryRow[]): void {
    for (const row of rows) {
      this.#handed.add(memberKey(row.table, row.rowId));
      if (!this.#members.has(row.rowId)) this.#members.set(row.rowId, row);
      this.nested.set(row.rowId, row);
      for (const field of row.mergeFields) this.#note(row.rowId, root(field));
    }
  }

  /** {@link Ranked}: the top plain fields each row's writes named, by row. */
  get cells(): ReadonlyMap<string, ReadonlySet<string>> {
    return this.#cells;
  }

  /** {@link Ranked}: row `id` as the run's last write left it, where this capture holds it. */
  left(table: string, id: string): GenericDocument | undefined {
    return this.#rows.get(memberKey(table, id)) ?? this.#inserted.get(id) ?? undefined;
  }

  /** {@link SupersededLaw}: the rows a mutation's handler read, by row. */
  get seen(): ReadonlySet<string> {
    return this.#read;
  }

  /** {@link SupersededLaw}: each top field of a room row the run read, `table\0rowId\0field`. */
  get fields(): ReadonlySet<string> {
    return this.#watched.fields;
  }

  /** {@link SupersededLaw}: a room row as a mutation's handler reads it, `met`, the index and
   * filter fields of the range that met it, counted read at once. */
  #watch(
    table: string,
    rowId: string,
    row: GenericDocument,
    met: readonly string[],
  ): GenericDocument {
    for (const field of met) this.#watched.field(table, rowId, root(field));
    return this.#watched.row(table, rowId, row);
  }

  #cell(table: string, id: string, fields: readonly string[]): void {
    const key = memberKey(table, id);
    const held = this.#cells.get(key) ?? new Set<string>();
    for (const field of fields) if (!field.startsWith("_")) held.add(field);
    this.#cells.set(key, held);
  }

  /** {@link Accessors} */
  #tracked(
    key: string,
    declared: ReadonlyMap<string, unknown> | undefined,
    row: GenericDocument,
  ): GenericDocument {
    if (declared === undefined || this.#sealed) return row;
    for (const top of new Set([...declared.keys()].map(root))) {
      if (!Object.hasOwn(row, top)) continue;
      let held = row[top];
      Object.defineProperty(row, top, {
        enumerable: true,
        configurable: true,
        get: () => {
          this.#note(key, top);
          return held;
        },
        set: (value: GenericDocument[string]) => {
          held = value;
        },
      });
    }
    return row;
  }

  #note(key: string, top: string): void {
    if (this.#sealed) return;
    const held = this.#touched.get(key);
    if (held === undefined) this.#touched.set(key, new Set([top]));
    else held.add(top);
  }

  /** {@link Accessors}, {@link Capability} */
  read(result?: unknown): QueryRow[] {
    this.#sealed = true;
    this.#watched.seal();
    if (result !== undefined) this.#returned(result);
    const out: QueryRow[] = [];
    for (const [key, row] of this.#members) {
      if (result === undefined || row.mergeFields.length === 0 || this.nested.get(key) === row) {
        out.push(row);
        continue;
      }
      const touched = this.#touched.get(key);
      const lazy = row.mergeFields.filter(
        (field) =>
          touched?.has(root(field)) !== true && fieldValue(row.fields, field) !== undefined,
      );
      if (lazy.length === 0) {
        out.push(row);
        continue;
      }
      const fields: GenericDocument = { ...row.fields };
      for (const top of new Set(lazy.map(root))) delete fields[top];
      out.push({
        ...row,
        fields,
        mergeFields: row.mergeFields.filter((field) => !lazy.includes(field)),
        lazy,
      });
    }
    return out;
  }

  /** {@link Returned} */
  #returned(value: unknown): void {
    const stack = [value];
    for (let next = stack.pop(); next !== undefined; next = stack.pop()) {
      if (Array.isArray(next)) {
        stack.push(...(next as unknown[]));
        continue;
      }
      if (typeof next !== "object" || next === null || next instanceof ArrayBuffer) continue;
      const descriptors = Object.getOwnPropertyDescriptors(next);
      // The capture is sealed, so reading an accessor `_id` counts nothing.
      const id: unknown = descriptors._id?.get?.call(next) ?? descriptors._id?.value;
      const key = typeof id === "string" && this.#members.has(id) ? id : undefined;
      for (const [name, descriptor] of Object.entries(descriptors))
        if (descriptor.get === undefined) stack.push(descriptor.value);
        else if (key !== undefined) {
          const touched = this.#touched.get(key);
          if (touched === undefined) this.#touched.set(key, new Set([name]));
          else touched.add(name);
        }
    }
  }

  /** {@link Seated} */
  clearMaterialized(rows?: readonly { table: string; rowId: string }[]): void {
    this.source?.enter();
    if (rows === undefined) {
      this.#rows.clear();
      this.#snapshot.clear();
      this.#inserted.clear();
    } else
      for (const { table, rowId } of rows) {
        this.#rows.delete(memberKey(table, rowId));
        this.#snapshot.delete(memberKey(table, rowId));
        this.#inserted.delete(rowId);
      }
  }

  /**
   * The rows a mutation's answer carries ({@link Written}), each named by `digests`, which keeps the
   * places of those its device holds as the run left them; a row the run inserted and wrote no more
   * is the value its insert wrote, read again by no index range.
   */
  async changes(digests: Digests): Promise<Change[]> {
    const changes = [];
    for (const { table, id, inserted } of this.ledger.rows()) {
      const known = this.#inserted.get(id) ?? (await this.known(table, id));
      const current = known === null ? null : this.#unstood(table, id, known);
      if (
        current === null
          ? inserted
          : !inserted &&
            (this.#read.has(memberKey(table, id)) || !this.#replaced.has(memberKey(table, id)))
      )
        continue;
      const change = digests.change(this.installation, table, id, current, inserted);
      if (change !== undefined) changes.push(change);
    }
    return changes;
  }

  private writer(): HostedWriter {
    if (this.writes === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A replicated query cannot write.");
    return this.writes;
  }

  private located(id: string): [table: string, id: GenericId<string>] {
    const [table, known] = this.lineages.address(id, this.tables);
    if (table === undefined || known === undefined) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Unable to resolve the table for an unqualified document ID.",
      );
    }
    return [table, known];
  }

  private write<V extends PatchValue<GenericDocument>>(
    tableOrId: string,
    idOrValue: GenericId<string> | V,
    maybeValue: V | undefined,
  ): [table: string, id: GenericId<string>, value: V] {
    if (typeof idOrValue === "string") {
      if (maybeValue === undefined)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A table write needs the document value.");
      return [tableOrId, idOrValue, owned(maybeValue)];
    }
    return [...this.located(tableOrId), owned(idOrValue)];
  }

  /**
   * Records each collaborative field a write names, the value it leaves, for the replay or the
   * hosted job that diffs it; a replace names every required one and removes the rest. Later
   * reads in the mutation return the value written. A row this mutation inserted takes the value
   * as its seed. {@link Removed}
   */
  private collaborative(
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

  /**
   * The held fields whose presence a write moves, each to the value the row's key then holds: a
   * removal takes the key, `undefined`, and a write of the kind's empty value on a row holding no
   * key states it, for a held field's presence is its row's key, which a render of the empty value
   * leaves as it stands ({@link Removed}).
   */
  #presence(
    table: string,
    value: PatchValue<GenericDocument>,
    whole: boolean,
    current: GenericDocument | null,
  ): Map<string, ConvexValue | undefined> {
    const out = new Map<string, ConvexValue | undefined>();
    const kinds = this.installation.kinds.get(table);
    for (const field of this.installation.mergeFields.get(table)?.keys() ?? []) {
      const kind = HeldKind.decode(kinds?.get(field));
      if (kind === undefined) continue;
      const written: ConvexValue | undefined = value[field];
      const held: ConvexValue | undefined = current?.[field];
      if (written === undefined) {
        if ((whole || Object.hasOwn(value, field)) && held !== undefined) out.set(field, undefined);
      } else if (held === undefined && Values.equal(written, Schema.empty(kind) ?? null))
        out.set(field, written);
    }
    return out;
  }

  private plainValue<T extends PatchValue<GenericDocument>>(table: string, value: T): T {
    const fields = this.installation.mergeFields.get(table);
    if (!fields || fields.size === 0) return value;
    const plain: T = { ...value };
    for (const field of fields.keys()) assignField(plain, field, DELETE_FIELD);
    return plain;
  }

  /**
   * The collaborative fields the insert of `id` names: each starts as its own field at seq 0, its
   * value the seed its first record writes.
   */
  private recordInitialMerge(
    declared: ReadonlyMap<string, unknown>,
    table: string,
    id: string,
    value: GenericDocument,
  ): void {
    for (const field of declared.keys()) {
      const seeded = fieldValue(value, field);
      if (seeded !== undefined) this.ledger.seed(table, id, field, seeded);
    }
  }
}

const DELETE_FIELD = Symbol("delete field");

/**
 * Refuses a row past Convex's document size with Convex's own text, typed, as the device refuses
 * it, answering the fields it stores. `id` is the length of the hosted id the row takes, or what
 * decides it from the row's size with the shortest one.
 */
export function bounded(
  row: Record<string, unknown>,
  id: number | ((shortest: number) => number),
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
  let measured: ReturnType<typeof Value.measure>;
  try {
    measured = Value.measure(stored);
  } catch (error) {
    if (error instanceof EmbeddedError) throw hostedFailure(error);
    throw error;
  }
  const { nesting } = measured;
  const shortest = DocumentSize.measure(stored, LIMITS.shortestId, measured.own);
  const length = typeof id === "number" ? id : id(shortest);
  const bytes = stored._id === undefined ? shortest - LIMITS.shortestId + length : shortest;
  const oversized = DocumentSize.refusal(bytes) ?? Value.nested(nesting);
  if (oversized !== undefined) throw inadmissible("limitExceeded", oversized);
  return stored;
}

/** {@link Owned}: a write's value as the run keeps it, a patch's removed fields kept as `undefined`. */
function owned<V extends PatchValue<GenericDocument>>(value: V): V {
  const copy: V = { ...value };
  for (const field of Object.keys(value)) {
    const held: unknown = value[field];
    if (typeof held === "object" && held !== null) assignField(copy, field, Value.clone(held));
  }
  return copy;
}

function assignField(value: Record<string, unknown>, field: string, written: unknown): void {
  if (written === DELETE_FIELD) delete value[field];
  else
    Object.defineProperty(value, field, {
      value: written,
      writable: true,
      enumerable: true,
      configurable: true,
    });
}

/** Whether a render's value equals `held`, which a put finding the field holding `held` trusts. */
export interface Compared {
  readonly held: unknown;
  readonly unmoved: boolean;
}

export interface Render {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly value: unknown;
  readonly compared?: Compared;
}

/** Values to write, by row and field, in the order first named. */
type Rows = Map<string, { table: string; id: string; fields: Map<string, unknown> }>;

/** The fields of row `id` in `rows`, added empty when absent. */
function fieldsOf(rows: Rows, table: string, id: string): Map<string, unknown> {
  const held = rows.get(memberKey(table, id));
  if (held !== undefined) return held.fields;
  const fields = new Map<string, unknown>();
  rows.set(memberKey(table, id), { table, id, fields });
  return fields;
}
