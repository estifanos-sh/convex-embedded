import type { GenericDataModel, GenericMutationCtx, GenericQueryCtx } from "convex/server";
import type { GenericId } from "convex/values";

import { Pointer } from "../lib/pointer";
import { LIMITS } from "../lib/limits";
import { Minted } from "../lib/minted";
import { record } from "../lib/record";
import { TableNumber } from "../lib/table";
import type { IdReference } from "../schema/id";
import type { Cut } from "../component/sequenced/cut";
import {
  Lineage as Minting,
  type Named,
  type Positions,
  type Span,
} from "../component/sequenced/lineage";
import type { Installation } from "./installation";
import { Inserts } from "./inserts";
import { Numbers } from "./numbers";
import { Value } from "../client/value";
import type {
  Filed,
  Lineage,
  Rendered,
  Respelled,
  Shared,
  Unhosted,
} from "../../../../docs/spec/fields/lineage.yaml";
import type { Behind, Spelled } from "../../../../docs/spec/storage/ids.md";
import type { Addressed, Calls, Runs } from "../../../../docs/spec/mutations/replay.yaml";
import type { Reads as Needed } from "../../../../docs/spec/fields/log.yaml";

type Ctx =
  | Pick<GenericQueryCtx<GenericDataModel>, "db" | "meta" | "runQuery">
  | Pick<GenericMutationCtx<GenericDataModel>, "db" | "meta" | "runQuery" | "runMutation">;

/**
 * The ids inside a collaborative value, between the deployment's hosted ids and the lineage ids
 * its groups hold ({@link Lineage}). A row a replica inserted is named by
 * the id that replica minted, before and after the deployment inserts it; any other row by its
 * hosted id. A handler reads and writes hosted ids; the groups it authors or verifies hold lineage
 * ids, so a replica's bytes and the deployment's compile of the same write are the same bytes.
 */
export class Lineages {
  /**
   * Hosted id to lineage id for the rows this replay inserted, which no insertion row names yet,
   * and for each id it handed for a minted one no replay inserted ({@link Behind}): a write naming
   * it stores the device's bytes, keyed by the hosted id alone, which names a row of one table; and
   * its reverse, each minted lineage id to the hosted id of the row it names. Read through
   * `#inserted` and `#minted`, which first take in {@link #took}.
   */
  readonly #held = {
    inserted: new Map<string, { readonly table: string; readonly lineage: string }>(),
    minted: new Map<string, string>(),
  };
  /** The rows a replay's inserts took (`Inserts.match`), which no lookup has asked for yet. */
  #took: readonly { table: string; id: string; localId?: string }[] = [];
  /**
   * Hosted id to lineage id for every row a read of a collaborative value named by a lineage id: a
   * write of that value back names the same rows, so reordering them looks nothing up again. A
   * hosted id read as it is says nothing of its lineage.
   */
  readonly #read = new Map<string, string>();
  readonly #found = new Map<string, string | null>();
  readonly #lineaged = new Map<string, string | null>();
  /** The keys of `#found` and of `#lineaged` that hold `null`, which `clear` forgets. */
  readonly #unfound = new Set<string>();
  readonly #unlineaged = new Set<string>();
  readonly #numbers = new Map<string, number | undefined>();
  readonly #tables = new Map<number, string>();
  readonly #expected: { table: string; id: string }[] = [];
  /** {@link Calls}: the ids the running record inserts, which no lookup finds before its replay,
   * kept as its envelope joins them and read as a set only once a lookup asks. */
  #inserting: { readonly text: string; ids?: ReadonlySet<string> } | undefined;

  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Installation,
  ) {}

  get #inserted(): ReadonlyMap<string, { readonly table: string; readonly lineage: string }> {
    this.#take();
    return this.#held.inserted;
  }

  get #minted(): ReadonlyMap<string, string> {
    this.#take();
    return this.#held.minted;
  }

  #take(): void {
    if (this.#took.length === 0) return;
    const took = this.#took;
    this.#took = [];
    for (const { table, id, localId } of took)
      if (localId !== undefined) this.inserted(table, id, localId);
  }

  /** Names a row this replay inserted by the id its replica minted for it. */
  inserted(table: string, hosted: string, lineage: string): void {
    this.#take();
    this.#held.inserted.set(hosted, { table, lineage });
    this.#held.minted.set(lineage, hosted);
  }

  /** Names each row a replay's inserts took, its device minted an id for, by that id. */
  took(rows: readonly { table: string; id: string; localId?: string }[]): void {
    this.#take();
    this.#took = rows;
  }

  /** The lineage of row `id` of `table` this replay inserted, or handed for a minted id. */
  #insertion(table: string, id: string): string | undefined {
    const held = this.#inserted.get(id);
    return held?.table === table ? held.lineage : undefined;
  }

  /**
   * `args` with each id a replica minted for a replicated table's row, at any position, as the
   * hosted id of the row a replay inserted for it, all looked up at once ({@link Behind}): a
   * handler is handed ids this deployment names. An id no replay has inserted goes as an id of
   * its table naming no row, as Convex answers an id of a row it does not hold. An id of `behind`,
   * which an earlier record of the run inserts, goes as minted: the run binds it ({@link Runs}).
   */
  async bind(
    args: Record<string, unknown>,
    behind: ReadonlySet<string> = new Set(),
  ): Promise<Record<string, unknown>> {
    const pending = this.#mints(args);
    for (const id of pending.keys()) if (this.#minted.has(id) || behind.has(id)) pending.delete(id);
    const found = await this.#look([...pending.values()]);
    const looked = new Map<string, string>();
    for (const [id, { table }] of pending) {
      const named = found.get(`${table}\u0000${id}`) ?? this.#missing(table, id);
      if (typeof named === "string") looked.set(id, named);
    }
    if (looked.size === 0 && this.#minted.size === 0) return args;
    const hosted = (id: string): string | undefined => looked.get(id) ?? this.#minted.get(id);
    const rewrite = (held: unknown): unknown => {
      if (typeof held === "string") return hosted(held) ?? held;
      if (Array.isArray(held)) {
        const items = held.map(rewrite);
        return items.some((item, at) => item !== held[at]) ? items : held;
      }
      const fields = record(held);
      if (fields === undefined) return held;
      let changed = false;
      const out: Record<string, unknown> = {};
      for (const [key, item] of Object.entries(fields)) {
        const next = rewrite(item);
        const name = hosted(key) ?? key;
        changed ||= next !== item || name !== key;
        out[name] = next;
      }
      return changed ? out : held;
    };
    return record(rewrite(args)) ?? args;
  }

  /** {@link Unhosted} */
  placed<T>(table: string, field: string, value: T): { value: T; ids: Positions[] } {
    const references = this.#references(table, field, value);
    if (references.length === 0) return { value, ids: [] };
    const unknown = new Set(
      this.#unknown(references).map(({ table: owner, id }) => `${owner}\u0000${id}`),
    );
    const named = ({ table: owner, id }: { table: string; id: string }) => {
      const key = `${owner}\u0000${id}`;
      return this.#insertion(owner, id) ?? this.#read.get(key) ?? this.#lineaged.get(key) ?? id;
    };
    const moves = references.some((reference) => named(reference) !== reference.id);
    return {
      value: moves ? Lineages.#rewrite(field, value, references, named) : value,
      ids: Lineages.#positions(
        references.flatMap(({ path, table: owner, id }) =>
          unknown.has(`${owner}\u0000${id}`)
            ? [{ path: Lineages.#within(path), table: owner }]
            : [],
        ),
      ),
    };
  }

  /**
   * A row and its values as every replica names them: the row by its lineage id, and each id its
   * table's validator types inside the values by its lineage id.
   */
  async row(
    table: string,
    id: string,
    value: Record<string, unknown> | undefined,
  ): Promise<{ id: string; value: Record<string, unknown> | undefined }> {
    const walk = this.installation.walks.get(table);
    const references =
      walk === undefined || value === undefined ? [] : this.#typed(walk.references(value));
    const named = await this.#named([...references, { table, id }]);
    if (value === undefined || references.length === 0) return { id: named({ table, id }), value };
    const copy = Value.clone(value);
    for (const reference of references) {
      const next = named(reference);
      if (next !== reference.id) new Pointer(reference.path).write(copy, next);
    }
    return { id: named({ table, id }), value: copy };
  }

  #unknown(references: readonly { table: string; id: string }[]): { table: string; id: string }[] {
    return [
      ...new Map(
        references
          .filter(
            ({ table: owner, id }) =>
              this.#insertion(owner, id) === undefined &&
              !this.#read.has(`${owner}\u0000${id}`) &&
              !this.#lineaged.has(`${owner}\u0000${id}`),
          )
          .map(({ table: owner, id }) => [`${owner}\u0000${id}`, { table: owner, id }]),
      ).values(),
    ];
  }

  static #positions(this: void, paths: readonly { path: string; table: string }[]): Positions[] {
    const runs = new Map<string, { path: string; table: string; at: number[] }>();
    const out: Positions[] = [];
    for (const { path, table } of paths) {
      const end = path.lastIndexOf("/");
      const segment = path.slice(end + 1);
      const at = Number(segment);
      if (end < 0 || String(at) !== segment || !Number.isSafeInteger(at) || at < 0) {
        out.push({ path, table });
        continue;
      }
      const parent = path.slice(0, end);
      const key = `${table}\u0000${parent}`;
      const run = runs.get(key) ?? { path: parent, table, at: [] };
      run.at.push(at);
      runs.set(key, run);
    }
    for (const { path, table, at } of runs.values()) {
      at.sort((left, right) => left - right);
      let from = 0;
      for (let next = 1; next <= at.length; next += 1) {
        if (next < at.length && at[next] === (at[next - 1] ?? 0) + 1) continue;
        out.push({ path, table, from: at[from] ?? 0, count: next - from });
        from = next;
      }
    }
    return out;
  }

  static #within(this: void, path: string): string {
    const end = path.indexOf("/", 1);
    return end === -1 ? "" : path.slice(end);
  }

  /** {@link Shared}: rows the run will name, looked up with the first lookup it makes at all. */
  expect(rows: readonly { table: string; id: string }[]): void {
    this.#expected.push(...rows);
  }

  /**
   * The lineage id of each hosted row `references` names, looking up only those not yet known of
   * a table whose rows keep their lineage ({@link Filed}): any other row is its own lineage once
   * no pair of the call names it.
   */
  async #named(
    references: readonly { table: string; id: string }[],
  ): Promise<(reference: { table: string; id: string }) => string> {
    const kept = ({ table: owner }: { table: string }) => this.installation.named.has(owner);
    const asked = this.#unknown(references).filter(kept);
    const pending =
      asked.length === 0 ? [] : this.#unknown([...asked, ...this.#expected]).filter(kept);
    const found =
      pending.length === 0
        ? []
        : await this.ctx.runQuery(this.installation.component.fields.lineages, {
            rows: pending.map(({ table: owner, id }) => ({ table: owner, id })),
          });
    pending.forEach(({ table: owner, id }, index) => {
      const lineage = found[index];
      this.#lineage(
        `${owner}\u0000${id}`,
        lineage === undefined || lineage === id ? null : lineage,
      );
      if (lineage !== undefined && lineage !== id) this.#find(`${owner}\u0000${lineage}`, id);
    });
    return ({ table: owner, id }) => {
      const key = `${owner}\u0000${id}`;
      return this.#insertion(owner, id) ?? this.#read.get(key) ?? this.#lineaged.get(key) ?? id;
    };
  }

  /**
   * `value`, as `table.field`'s groups hold it, with each lineage id as the hosted id it names. A
   * minted id no replay inserted is the id of its table naming no row ({@link Behind}), as the
   * handler that wrote it was handed it.
   */
  async hosted<T>(table: string, field: string, value: T): Promise<T> {
    const [moved = []] = await this.ids(table, field, [value]);
    if (moved.length === 0) return value;
    const copy = Value.clone(value);
    const root: Record<string, T> = { [field]: copy };
    for (const { path, id } of moved) new Pointer(path).write(root, id);
    return root[field] ?? copy;
  }

  /** Each id of each of `values` whose hosted id is another, by its path from the field ({@link Rendered}). */
  async ids(
    table: string,
    field: string,
    values: readonly unknown[],
  ): Promise<{ readonly path: string; readonly id: string }[][]> {
    const references = values.map((value) => this.#references(table, field, value));
    const local = this.#minted;
    // A hosted id names its own row: only an id a replica minted is looked up, once.
    const found = await this.#look(
      references
        .flat()
        .filter(
          ({ table: owner, id }) =>
            !local.has(id) && !this.#found.has(`${owner}\u0000${id}`) && Minted.owner(id) === owner,
        )
        .map(({ table: owner, id }) => ({ table: owner, lineage: id })),
    );
    return references.map((held) =>
      held.flatMap(({ path, table: owner, id }) => {
        const hosted = local.get(id) ?? found.get(`${owner}\u0000${id}`) ?? this.#behind(owner, id);
        if (hosted === id) return [];
        this.#read.set(`${owner}\u0000${hosted}`, id);
        return [{ path, id: hosted }];
      }),
    );
  }

  /** {@link Shared}, {@link Calls} */
  async find(values: unknown, inserting: string): Promise<void> {
    this.#inserting = inserting.length === 0 ? undefined : { text: inserting };
    await this.#look([...this.#mints(values).values()]);
  }

  /** The hosted id of the row a replica minted `id` for, where a lookup or an insert of the call
   * found it, looking nothing up ({@link Respelled}). */
  spelled(id: string): string | undefined {
    const table = Minted.owner(id);
    const found = table === undefined ? undefined : this.#found.get(`${table}\u0000${id}`);
    return typeof found === "string" ? found : this.#minted.get(id);
  }

  /** {@link Runs}: of `inserted`, the pairs of the rows an earlier record of the run inserted,
   * by lineage, those whose minted id `values` name. */
  pairs(values: unknown, inserted: ReadonlyMap<string, Named>): Named[] {
    if (inserted.size === 0) return [];
    return [...this.#mints(values).keys()].flatMap((id) => {
      const pair = inserted.get(id);
      return pair === undefined ? [] : [pair];
    });
  }

  /** Whether `values` name a minted id of `ids`. */
  names(values: unknown, ids: ReadonlySet<string>): boolean {
    if (ids.size === 0) return false;
    for (const id of this.#mints(values).keys()) if (ids.has(id)) return true;
    return false;
  }

  /** The index ranges {@link find} of `values` would read ({@link Minting.spans}), none where it
   * looks nothing up, the ids of `behind`, which an earlier record of the run inserts, held
   * ({@link Runs}). */
  asked(values: unknown, inserting: string, behind: ReadonlySet<string> = new Set()): Span[] {
    const rows = [...this.#mints(values).values()];
    if (
      rows.every(
        ({ table, lineage }) => this.#found.has(`${table}\u0000${lineage}`) || behind.has(lineage),
      )
    )
      return [];
    const own = new Set(Inserts.minted(inserting));
    const { pending, held } = this.#split(
      rows,
      (lineage) => own.has(lineage) || behind.has(lineage),
    );
    return pending.length === 0 ? [] : Minting.spans(pending, held);
  }

  /** {@link Shared}: but the rows of `taken`, by hosted id. */
  known(taken: ReadonlySet<string> = new Set()): Named[] {
    const out = new Map<string, Named>();
    const add = (key: string, lineage: string | null | undefined): void => {
      const [table, id] = key.split("\u0000");
      if (table === undefined || id === undefined || typeof lineage !== "string") return;
      out.set(key, { table, id, lineage });
    };
    for (const [id, { table, lineage }] of this.#held.inserted)
      if (!taken.has(id)) add(`${table}\u0000${id}`, lineage);
    for (const { table, id, localId } of this.#took)
      if (!taken.has(id)) add(`${table}\u0000${id}`, localId);
    for (const held of [this.#read, this.#lineaged])
      for (const [key, lineage] of held) add(key, lineage);
    for (const [key, id] of this.#found) {
      const [table, lineage] = key.split("\u0000");
      if (typeof id === "string" && table !== undefined) add(`${table}\u0000${id}`, lineage);
    }
    return [...out.values()];
  }

  /** {@link Behind} */
  number(table: string): number | undefined {
    if (!this.#numbers.has(table)) this.#learn(table, Numbers.of(this.ctx.db, table));
    return this.#numbers.get(table);
  }

  /** {@link Spelled} */
  holds(table: string, id: string): boolean {
    const number = TableNumber.decode(id);
    if (number === undefined) return false;
    const known = this.#numbers.get(table);
    if (known !== undefined) return known === number;
    const found =
      table === "_storage" || table === "_scheduled_functions"
        ? this.ctx.db.system.normalizeId(table, id)
        : this.ctx.db.normalizeId(table, id);
    if (found === null) return false;
    const learned = TableNumber.decode(found);
    this.#learn(table, learned);
    return learned === number;
  }

  /** {@link Addressed}: the table of `tables` an id named without one addresses, or none. */
  address(id: string, tables: ReadonlySet<string>): [table?: string, id?: GenericId<string>] {
    const number = TableNumber.decode(id);
    const named = number === undefined ? undefined : this.#tables.get(number);
    for (const table of named === undefined ? tables : tables.has(named) ? [named] : []) {
      const known = this.#numbers.get(table);
      if (number !== undefined && known !== undefined && known !== number) continue;
      const found = this.ctx.db.normalizeId(table, id);
      if (found === null) continue;
      this.#learn(table, TableNumber.decode(found));
      return [table, found];
    }
    return [];
  }

  /** {@link Addressed}: `table`'s number, as the id of a row of it the deployment read names it. */
  learn(table: string, id: string): void {
    if (this.#numbers.get(table) !== undefined) return;
    const number = TableNumber.decode(id);
    if (number !== undefined) this.#learn(table, number);
  }

  #learn(table: string, number: number | undefined): void {
    this.#numbers.set(table, number);
    if (number !== undefined) this.#tables.set(number, table);
  }

  /** {@link Behind} */
  get numbers(): { table: string; number: number }[] {
    return [...this.#numbers].flatMap(([table, number]) =>
      number === undefined ? [] : [{ table, number }],
    );
  }

  /** {@link Rendered}: each minted id `cuts` place is hosted as the component call's `named` pairs it, or not yet. */
  answered(cuts: readonly Cut[], named: readonly Named[]): void {
    const pairs = new Map(named.map(({ table, id, lineage }) => [`${table}\u0000${lineage}`, id]));
    for (const { table, lineage } of Minting.minting(Minting.values(cuts)).values()) {
      const id = pairs.get(`${table}\u0000${lineage}`) ?? null;
      this.#find(`${table}\u0000${lineage}`, id);
      if (id !== null) this.#lineage(`${table}\u0000${id}`, lineage);
    }
  }

  /**
   * {@link Shared}: the pairs known of the ids `values` hold, on either side of a pair, which a
   * nested call and a record's run are handed.
   */
  given(values: unknown): Named[] {
    const ids = new Set<string>();
    const walk = (held: unknown): void => {
      if (typeof held === "string") ids.add(held);
      else if (Array.isArray(held)) for (const item of held) walk(item);
      else for (const item of Object.values(record(held) ?? {})) walk(item);
    };
    walk(values);
    const out = new Map<string, Named>();
    const minted = (table: string, id: string, lineage: string): void => {
      out.set(`${table}\u0000${id}`, { table, id, lineage });
    };
    for (const id of ids) {
      const owner = Minted.owner(id);
      // Longer than any hosted id and minted by no device (a record's joined inserts): no pair
      // names it, and keying every table by it would hash it whole once a table.
      if (owner === undefined && id.length > LIMITS.longestId) continue;
      const hosted = this.#minted.get(id);
      if (owner !== undefined && hosted !== undefined) minted(owner, hosted, id);
      for (const table of this.installation.walks.keys()) {
        const key = `${table}\u0000${id}`;
        const lineage =
          this.#insertion(table, id) ?? this.#read.get(key) ?? this.#lineaged.get(key);
        if (lineage !== undefined) minted(table, id, lineage ?? id);
        const found = this.#found.get(key);
        if (typeof found === "string") minted(table, found, id);
      }
    }
    return [...out.values()];
  }

  /**
   * {@link Shared}: the pairs known that `handed` did not give, with each hosted id a lookup found
   * names itself, which holds while the record runs and {@link clear} forgets after it, but the
   * rows of `taken`, by hosted id.
   */
  learned(handed: readonly Named[], taken: ReadonlySet<string> = new Set()): Named[] {
    const given = new Set(
      handed.map(({ table, id, lineage }) => `${table}\u0000${id}\u0000${lineage}`),
    );
    const known = this.known(taken);
    const mapped = new Set(known.map(({ table, id }) => `${table}\u0000${id}`));
    const selves = [...this.#lineaged].flatMap(([key, lineage]) => {
      const [table, id] = key.split("\u0000");
      return lineage !== null || mapped.has(key) || table === undefined || id === undefined
        ? []
        : [{ table, id, lineage: id }];
    });
    return [...known, ...selves].filter(
      ({ table, id, lineage }) => !given.has(`${table}\u0000${id}\u0000${lineage}`),
    );
  }

  /** Takes the pairs and table numbers an earlier record's lookups found ({@link Shared}). */
  hand(pairs: readonly Named[], numbers: readonly { table: string; number: number }[]): void {
    for (const { table, number } of numbers) this.#learn(table, number);
    for (const { table, id, lineage } of pairs) {
      if (lineage === id) {
        if (!this.#lineaged.has(`${table}\u0000${id}`)) this.#lineage(`${table}\u0000${id}`, null);
        continue;
      }
      this.#find(`${table}\u0000${lineage}`, id);
      this.#lineage(`${table}\u0000${id}`, lineage);
    }
  }

  /** The first of `fields` whose row is an id minted for another table than the field's, or for no replicated one. */
  stray(fields: readonly { table: string; rowId: string }[]): string | undefined {
    return fields.find(({ table, rowId }) => {
      const owner = Minted.owner(rowId);
      return (
        owner !== undefined && (owner !== table || !this.installation.tableNames.includes(table))
      );
    })?.rowId;
  }

  async bindFields<Field extends { table: string; rowId: string }>(
    fields: readonly Field[],
  ): Promise<Field[]> {
    const mints = this.#mints(fields.map(({ rowId }) => rowId));
    const found = await this.#look([...mints.values()]);
    return fields.map((field) => {
      const minted = mints.get(field.rowId);
      const hosted =
        minted === undefined ? undefined : found.get(`${minted.table}\u0000${minted.lineage}`);
      return typeof hosted === "string" ? { ...field, rowId: hosted } : field;
    });
  }

  /** {@link Needed}: `rows` by the ids this deployment names them by, each minted one by the row
   * a lookup of the call found or its replay inserted, looking nothing up; a minted id none found
   * goes, and its row is read only by a miss. */
  found<Row extends { table: string; rowId: string }>(rows: readonly Row[]): Row[] {
    return rows.flatMap((row) => {
      const table = Minted.owner(row.rowId);
      if (table === undefined) return [row];
      const hosted = this.#minted.get(row.rowId) ?? this.#found.get(`${table}\u0000${row.rowId}`);
      return typeof hosted === "string" ? [{ ...row, rowId: hosted }] : [];
    });
  }

  /** Forgets each id no lookup found, which a later insert may name; a found pair never moves. */
  clear(): void {
    this.#inserting = undefined;
    for (const key of this.#unfound) this.#found.delete(key);
    for (const key of this.#unlineaged) this.#lineaged.delete(key);
    this.#unfound.clear();
    this.#unlineaged.clear();
  }

  #find(key: string, id: string | null): void {
    this.#found.set(key, id);
    if (id === null) this.#unfound.add(key);
    else if (this.#unfound.size > 0) this.#unfound.delete(key);
  }

  #lineage(key: string, lineage: string | null): void {
    this.#lineaged.set(key, lineage);
    if (lineage === null) this.#unlineaged.add(key);
    else if (this.#unlineaged.size > 0) this.#unlineaged.delete(key);
  }

  /** {@link Behind}: the hosted spelling of minted `id`, a row of `table` the deployment does not hold. */
  #missing(table: string, id: string): string | undefined {
    const number = this.number(table);
    if (number === undefined) return undefined;
    const internal = new Uint8Array(16);
    Minted.pack(id, Minted.split(id), internal, 0);
    const hosted = TableNumber.encode(number, internal);
    this.inserted(table, hosted, id);
    return hosted;
  }

  #behind(table: string, id: string): string {
    return Minted.owner(id) === table && this.installation.tableNames.includes(table)
      ? (this.#missing(table, id) ?? id)
      : id;
  }

  #mints(held: unknown): Map<string, { table: string; lineage: string }> {
    const out = new Map<string, { table: string; lineage: string }>();
    const note = (text: string) => {
      const table = Minted.owner(text);
      if (table !== undefined && this.installation.tableNames.includes(table))
        out.set(text, { table, lineage: text });
    };
    const visit = (value: unknown): void => {
      if (typeof value === "string") note(value);
      else if (Array.isArray(value)) for (const item of value) visit(item);
      else
        for (const [key, item] of Object.entries(record(value) ?? {})) {
          note(key);
          visit(item);
        }
    };
    visit(held);
    return out;
  }

  async #look(
    rows: readonly { table: string; lineage: string }[],
  ): Promise<ReadonlyMap<string, string | null>> {
    const { pending, held } = this.#split(rows, (lineage) => this.#inserts(lineage));
    if (pending.length > 0) {
      const found = await this.ctx.runQuery(this.installation.component.fields.named, {
        rows: pending,
        held,
      });
      pending.forEach(({ table, lineage }, at) => {
        const named = found[at];
        this.#find(`${table}\u0000${lineage}`, typeof named === "string" ? named : null);
        if (typeof named === "string") this.#lineage(`${table}\u0000${named}`, lineage);
      });
    }
    return this.#found;
  }

  /**
   * {@link Shared}: `rows` a lookup asks for, those no lookup of the call found and the record does
   * not insert (`own`), and the rest, held, whose pages only join its runs.
   */
  #split(
    rows: readonly { table: string; lineage: string }[],
    own: (lineage: string) => boolean,
  ): { pending: { table: string; lineage: string }[]; held: { table: string; lineage: string }[] } {
    const pending = new Map<string, { table: string; lineage: string }>();
    const held = new Map<string, { table: string; lineage: string }>();
    for (const row of rows) {
      const key = `${row.table}\u0000${row.lineage}`;
      (this.#found.has(key) || own(row.lineage) ? held : pending).set(key, row);
    }
    return { pending: [...pending.values()], held: [...held.values()] };
  }

  /** Whether the running record inserts the row minted `lineage`, whose table the id names. */
  #inserts(lineage: string): boolean {
    const inserting = this.#inserting;
    if (inserting === undefined) return false;
    inserting.ids ??= new Set(Inserts.minted(inserting.text));
    return inserting.ids.has(lineage);
  }

  #references(table: string, field: string, value: unknown) {
    const walk = this.installation.walks.get(table);
    if (walk === undefined || value === undefined) return [];
    return this.#typed(walk.references({ [field]: value }));
  }

  /**
   * Each reference with the one table its id names: the table a replica minted it for, else the
   * one table its position allows, else the table whose hosted ids it decodes as.
   */
  #typed(references: readonly IdReference[]): { path: string; table: string; id: string }[] {
    return references.flatMap(({ path, tables, id }) => {
      const minted = Minted.owner(id);
      const table =
        minted !== undefined && tables.includes(minted)
          ? minted
          : tables.length === 1
            ? tables[0]
            : tables.find((held) =>
                held === "_storage" || held === "_scheduled_functions"
                  ? this.ctx.db.system.normalizeId(held, id) !== null
                  : this.ctx.db.normalizeId(held, id) !== null,
              );
      return table === undefined ? [] : [{ path, table, id }];
    });
  }

  static #rewrite<T>(
    field: string,
    value: T,
    references: readonly { path: string; table: string; id: string }[],
    mapped: (reference: { table: string; id: string }) => string,
  ): T {
    // Each reference's path starts at the field, so the copy is wrapped the way it was read; a
    // cell holding a bare id is the field itself, which the wrapper's slot answers.
    const copy = Value.clone(value);
    const root: Record<string, T> = { [field]: copy };
    for (const reference of references) {
      const next = mapped(reference);
      if (next !== reference.id) new Pointer(reference.path).write(root, next);
    }
    return root[field] ?? copy;
  }
}
