import type {
  GenericDataModel,
  GenericDocument,
  GenericMutationCtx,
  GenericQueryCtx,
} from "convex/server";
import type { GenericId } from "convex/values";

import { Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { hashValue } from "../lib/hash";
import { Pointer } from "../lib/pointer";
import { Minted } from "../lib/minted";
import { record } from "../lib/record";
import { TableNumber } from "../lib/table";
import type { IdReference } from "../schema/id";
import { type Named, type Positions } from "../component/sequenced/lineage";
import type { Installation } from "./installation";
import { Inserts } from "./inserts";
import { Value } from "../client/value";
import { EMBEDDED, Embedded } from "../schema/embedded";
import { type Pair, Pairs } from "../schema/pairs";
import { Mentions } from "../component/sequenced/mentions";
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
import type { Linked } from "../../../../docs/spec/mutations/revisions.yaml";
import type {
  Uninserted,
  Row as RowLaw,
  Carried,
  Inline,
} from "../../../../docs/spec/fields/lineage.yaml";

/** {@link Spelled} */
const UNNUMBERED = "A".repeat(22);

/** {@link Carried}, {@link Behind} */
interface Hosted {
  readonly id: string;
  readonly kind: "inserted" | "behind";
}

/** {@link Inline} */
interface Known {
  read?: string;
  lineage?: string | null;
  hosted?: string | null;
}

/** {@link Inline} */
interface Rows {
  get(table: string, id: GenericId<string>): Promise<GenericDocument | null>;
  /** docs/spec/sync/push.yaml, Chained: a read asks the component for a minted id's row, and a
   * write does not, for its device names each row by its hosted id. */
  readonly asks?: true;
}

type Ctx =
  | Pick<GenericQueryCtx<GenericDataModel>, "db" | "meta" | "runQuery">
  | Pick<GenericMutationCtx<GenericDataModel>, "db" | "meta" | "runQuery" | "runMutation">;

/** {@link Lineage}, {@link RowLaw}, {@link Rendered} */
export class Lineages {
  /** {@link Behind} */
  readonly #held = {
    inserted: new Map<string, { readonly table: string; readonly lineage: string }>(),
    minted: new Map<string, Hosted>(),
  };
  #took: readonly { table: string; id: string; localId?: string }[] = [];
  /** {@link Inline} */
  readonly #ids = new Map<string, Map<string, Known>>();
  /** {@link Inline} */
  readonly #deleted = new Map<string, Set<string>>();
  /** {@link Uninserted} */
  readonly #unknowns = new Map<string, Set<string>>();
  readonly #numbers = new Map<string, number | undefined>();
  /** {@link Addressed} */
  readonly #tabled = new Map<string, string>();
  readonly #tables = new Map<number, string>();
  readonly #expected: { table: string; id: string }[] = [];
  /** {@link Calls} */
  #inserting: { readonly text: string; ids?: ReadonlySet<string> } | undefined;
  /** {@link Inline} */
  #minting: ReadonlyMap<string, readonly string[]> = new Map();
  /** docs/spec/mutations/revisions.yaml, Inserted */
  #places: ReadonlyMap<string, number> = new Map();

  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    private readonly rows: Rows,
  ) {}

  get #inserted(): ReadonlyMap<string, { readonly table: string; readonly lineage: string }> {
    this.#take();
    return this.#held.inserted;
  }

  get #minted(): ReadonlyMap<string, Hosted> {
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

  /** {@link Carried}, {@link Inline} */
  inserted(table: string, hosted: string, lineage: string): void {
    this.#hold(table, lineage, { id: hosted, kind: "inserted" });
  }

  /** {@link Carried}, {@link Behind} */
  #hold(table: string, lineage: string, hosted: Hosted): void {
    this.#take();
    this.#held.inserted.set(hosted.id, { table, lineage });
    this.#held.minted.set(lineage, hosted);
  }

  /** {@link Inline} */
  mint(inserts: string): void {
    const minting = new Map<string, string[]>();
    const places = new Map<string, number>();
    for (const { table, localId } of new Inserts(inserts).entries()) {
      const held = minting.get(table) ?? [];
      places.set(localId, held.length);
      held.push(localId);
      minting.set(table, held);
    }
    this.#minting = minting;
    this.#places = places;
  }

  /** {@link Inline} */
  minted(table: string, place: number): string | undefined {
    return this.#minting.get(table)?.[place];
  }

  /** docs/spec/mutations/revisions.yaml, Inserted */
  place(lineage: string): number | undefined {
    return this.#places.get(lineage);
  }

  /** {@link Inline} */
  async refs(
    table: string,
    value: Record<string, unknown>,
    kept: (path: string, id: string) => string | undefined = () => undefined,
  ): Promise<Pairs> {
    const pairs = new Map<string, Pair>();
    const walk = this.installation.walks.get(table);
    if (walk === undefined) return Pairs.NONE;
    const { audiences, replicated } = this.installation;
    const field = audiences[table];
    const audience = field === undefined ? undefined : value[field];
    const fresh = new Set<string>();
    for (const { path, tables, id } of walk.references(value)) {
      const owner = this.#owner(tables, id);
      if (owner === undefined || !replicated.has(owner) || !this.takes(owner, id)) continue;
      const stood = kept(path, id);
      if (stood === undefined) fresh.add(id);
      else if (fresh.has(id)) continue;
      const lineage =
        stood ??
        (this.#deleted.get(owner)?.has(id) === true
          ? id
          : (this.#known(owner, id) ?? (await this.lineage(owner, id))));
      if (lineage !== id || id === audience) pairs.set(id, { table: owner, id, lineage });
      else pairs.delete(id);
    }
    return Pairs.encode(pairs.values());
  }

  /** {@link Inline} */
  async own(
    table: string,
    field: string,
    value: unknown,
    current: unknown,
    held: Embedded,
  ): Promise<boolean> {
    const owner = this.installation.walks.get(table)?.table(field);
    if (owner === undefined || typeof value !== "string") return false;
    if (value === current) return true;
    for (const id of [current, value])
      if (typeof id === "string" && (held.paired(id) ?? id) !== id) return false;
    if (!this.installation.replicated.has(owner)) return true;
    if (this.#deleted.get(owner)?.has(value) === true) return true;
    return (this.#known(owner, value) ?? (await this.lineage(owner, value))) === value;
  }

  /** {@link Inline} */
  async restamped(
    table: string,
    current: GenericDocument,
    next: GenericDocument,
    embedded: Embedded,
    written?: readonly string[],
  ): Promise<Embedded | undefined> {
    const was = current[EMBEDDED] === next[EMBEDDED] ? embedded : Embedded.decode(current);
    const stray = this.installation.stray(table, current, was);
    const walk = this.installation.walks.get(table);
    const audience = this.installation.audiences[table];
    if (written !== undefined && was === embedded && stray === undefined) {
      let own = true;
      for (const field of written)
        if (field === audience || walk?.names(field) === true)
          own &&= await this.own(table, field, next[field], current[field], was);
      if (own) {
        const [left, entered] = audience === undefined ? [] : [current[audience], next[audience]];
        if (typeof left !== "string" || typeof entered !== "string" || left === entered)
          return undefined;
        const owner = walk?.table(audience ?? "");
        const kept = [...was.pairs].filter(({ id }) => id !== left);
        if (owner !== undefined) kept.push({ table: owner, id: entered, lineage: entered });
        return embedded.filed(embedded.lineage, Pairs.encode(kept));
      }
    }
    const standing = new Map(walk?.references(current).map(({ path, id }) => [path, id]));
    const pairs = await this.refs(table, next, (path, id) =>
      id === stray || standing.get(path) !== id ? undefined : (was.paired(id) ?? id),
    );
    if (pairs.same(embedded.pairs)) return undefined;
    return embedded.filed(embedded.lineage, pairs);
  }

  /** {@link Inline} */
  deleted(table: string, id: string): void {
    Lineages.#add(this.#deleted, table, id);
  }

  /** docs/spec/mutations/revisions.yaml, Bound */
  async bound(table: string, id: string): Promise<string> {
    const held = await this.lineage(table, id);
    if (held !== id) return held;
    const [recorded = id] = await this.ctx.runQuery(this.installation.component.rows.lineages, {
      rows: [{ table, id }],
    });
    this.#lineage(table, id, recorded === id ? null : recorded);
    return recorded;
  }

  /** docs/spec/mutations/revisions.yaml, Bound */
  async refusal(place: string): Promise<string> {
    for (const table of this.installation.replicated)
      if (this.ctx.db.normalizeId(table, place) !== null) return await this.bound(table, place);
    return place;
  }

  /** {@link Inline} */
  async lineage(table: string, id: string): Promise<string> {
    const known = this.#known(table, id);
    if (known !== undefined) return known;
    const normalized = this.ctx.db.normalizeId(table, id);
    const row = normalized === null ? null : await this.rows.get(table, normalized);
    const lineage = row === null ? undefined : Embedded.decode(row).lineage;
    this.#lineage(table, id, lineage === undefined || lineage === id ? null : lineage);
    return lineage ?? id;
  }

  #known(table: string, id: string): string | undefined {
    const known = this.#of(table, id);
    return (
      this.insertion(table, id) ??
      known?.read ??
      (known?.lineage === undefined ? undefined : (known.lineage ?? id))
    );
  }

  /** {@link Carried} */
  took(rows: readonly { table: string; id: string; localId?: string }[]): void {
    this.#take();
    this.#took = rows;
  }

  /** {@link Carried} */
  insertion(table: string, id: string): string | undefined {
    const held = this.#inserted.get(id);
    return held?.table === table ? held.lineage : undefined;
  }

  /** {@link Behind}, {@link Runs} */
  async bind(
    args: Record<string, unknown>,
    behind: ReadonlySet<string> = new Set(),
  ): Promise<Record<string, unknown>> {
    const mints = this.#mints(args);
    const pending = new Map(mints);
    for (const id of pending.keys()) if (this.#minted.has(id) || behind.has(id)) pending.delete(id);
    await this.#look([...pending.values()]);
    const looked = new Map<string, string>();
    for (const [id, { table }] of pending) {
      const named = this.#hosted(table, id) ?? this.#missing(table, id);
      if (typeof named === "string") looked.set(id, named);
    }
    const hosted = new Map<string, string>();
    for (const id of mints.keys()) {
      const named = looked.get(id) ?? this.#minted.get(id)?.id;
      if (named !== undefined) hosted.set(id, named);
    }
    return record(new Mentions(args).respell(hosted)) ?? args;
  }

  /** {@link Unhosted} */
  placed<T>(table: string, field: string, value: T): { value: T; ids: Positions[] } {
    const references = this.#references(table, field, value);
    if (references.length === 0) return { value, ids: [] };
    const unknown = Lineages.#keyed(this.#unknown(references));
    const named = ({ table: owner, id }: { table: string; id: string }) => {
      return this.#known(owner, id) ?? id;
    };
    const moves = references.some((reference) => named(reference) !== reference.id);
    return {
      value: moves ? Lineages.#rewrite(field, value, references, named) : value,
      ids: Lineages.#positions(
        references.flatMap(({ path, table: owner, id }) =>
          unknown.get(owner)?.has(id) === true
            ? [{ path: Lineages.#within(path), table: owner }]
            : [],
        ),
      ),
    };
  }

  /** {@link RowLaw} */
  /** docs/spec/mutations/revisions.yaml, Content */
  async #carried(
    table: string,
    id: string,
    references: readonly { table: string; id: string }[],
  ): Promise<ReadonlyMap<string, string>> {
    const carried = new Map<string, string>();
    const loose = [...references, { table, id }].filter(
      ({ table: owner }) =>
        this.installation.replicated.has(owner) && !this.installation.named.has(owner),
    );
    if (loose.length === 0) return carried;
    const normalized = this.ctx.db.normalizeId(table, id);
    const row = normalized === null ? null : await this.rows.get(table, normalized);
    const held = row === null ? undefined : Embedded.decode(row);
    if (held?.lineage !== undefined) carried.set(id, held.lineage);
    /** {@link Linked} */
    for (const reference of loose) {
      if (reference.id === id) continue;
      carried.set(
        reference.id,
        held?.paired(reference.id) ?? (await this.lineage(reference.table, reference.id)),
      );
    }
    return carried;
  }

  async row(
    table: string,
    id: string,
    value: Record<string, unknown> | undefined,
  ): Promise<{ id: string; value: Record<string, unknown> | undefined }> {
    const walk = this.installation.walks.get(table);
    const references =
      walk === undefined || value === undefined ? [] : this.#typed(walk.references(value));
    const kept = await this.#named([...references, { table, id }]);
    const carried = await this.#carried(table, id, references);
    const named = (reference: { table: string; id: string }) =>
      this.installation.named.has(reference.table)
        ? kept(reference)
        : (carried.get(reference.id) ?? kept(reference));
    if (value === undefined || references.length === 0) return { id: named({ table, id }), value };
    const copy = Value.clone(value);
    for (const reference of references) {
      const next = named(reference);
      if (next !== reference.id) new Pointer(reference.path).write(copy, next);
    }
    return { id: named({ table, id }), value: copy };
  }

  #unknown(references: readonly { table: string; id: string }[]): { table: string; id: string }[] {
    const unknown = Lineages.#keyed(
      references.filter(
        ({ table: owner, id }) =>
          this.insertion(owner, id) === undefined &&
          this.#of(owner, id)?.read === undefined &&
          this.#of(owner, id)?.lineage === undefined,
      ),
    );
    return [...unknown].flatMap(([owner, ids]) => [...ids].map((id) => ({ table: owner, id })));
  }

  /** {@link Inline} */
  static #slot<V>(this: void, slots: Map<string, Map<string, V>>, key: string): Map<string, V> {
    const held = slots.get(key);
    if (held !== undefined) return held;
    const made = new Map<string, V>();
    slots.set(key, made);
    return made;
  }

  static #keyed(
    this: void,
    rows: readonly { table: string; id: string }[],
  ): Map<string, Set<string>> {
    const out = new Map<string, Set<string>>();
    for (const { table, id } of rows) {
      const ids = out.get(table) ?? new Set<string>();
      out.set(table, ids);
      ids.add(id);
    }
    return out;
  }

  static #positions(this: void, paths: readonly { path: string; table: string }[]): Positions[] {
    const runs = new Map<string, Map<string, { path: string; table: string; at: number[] }>>();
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
      const tabled =
        runs.get(table) ?? new Map<string, { path: string; table: string; at: number[] }>();
      runs.set(table, tabled);
      const run = tabled.get(parent) ?? { path: parent, table, at: [] };
      run.at.push(at);
      tabled.set(parent, run);
    }
    for (const { path, table, at } of [...runs.values()].flatMap((tabled) => [
      ...tabled.values(),
    ])) {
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

  /** {@link Shared} */
  expect(rows: readonly { table: string; id: string }[]): void {
    this.#expected.push(...rows);
  }

  /** {@link Filed} */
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
        : await this.ctx.runQuery(this.installation.component.rows.lineages, {
            rows: pending.map(({ table: owner, id }) => ({ table: owner, id })),
          });
    pending.forEach(({ table: owner, id }, index) => {
      const lineage = found[index];
      this.#lineage(owner, id, lineage === undefined || lineage === id ? null : lineage);
      if (lineage !== undefined && lineage !== id) this.#find(owner, lineage, id);
    });
    return ({ table: owner, id }) => {
      return this.#known(owner, id) ?? id;
    };
  }

  /** {@link Behind} */
  async hosted<T>(table: string, field: string, value: T): Promise<T> {
    const [moved = []] = await this.ids(table, field, [value]);
    if (moved.length === 0) return value;
    const copy = Value.clone(value);
    const root: Record<string, T> = { [field]: copy };
    for (const { path, id } of moved) new Pointer(path).write(root, id);
    return root[field] ?? copy;
  }

  /** {@link Rendered} */
  async ids(
    table: string,
    field: string,
    values: readonly unknown[],
  ): Promise<{ readonly path: string; readonly id: string }[][]> {
    const references = values.map((value) => this.#references(table, field, value));
    const local = this.#minted;
    /** {@link Shared} */
    await this.#look(
      references
        .flat()
        .filter(
          ({ table: owner, id }) =>
            !local.has(id) && this.#hosted(owner, id) === undefined && Minted.owner(id) === owner,
        )
        .map(({ table: owner, id }) => ({ table: owner, lineage: id })),
    );
    return references.map((held) =>
      held.flatMap(({ path, table: owner, id }) => {
        const hosted = local.get(id)?.id ?? this.#hosted(owner, id) ?? this.#behind(owner, id);
        if (hosted === id) return [];
        this.#at(owner, hosted).read = id;
        return [{ path, id: hosted }];
      }),
    );
  }

  /** {@link Shared}, {@link Calls} */
  async find(values: unknown, inserting: string): Promise<void> {
    this.#inserting = inserting.length === 0 ? undefined : { text: inserting };
    await this.#look([...this.#mints(values).values()]);
  }

  /** {@link Respelled} */
  spelled(id: string): string | undefined {
    const table = Minted.owner(id);
    const found = table === undefined ? undefined : this.#hosted(table, id);
    return typeof found === "string" ? found : this.#minted.get(id)?.id;
  }

  /** {@link Runs} */
  pairs(values: unknown, inserted: ReadonlyMap<string, Named>): Named[] {
    if (inserted.size === 0) return [];
    return [...this.#mints(values).keys()].flatMap((id) => {
      const pair = inserted.get(id);
      return pair === undefined ? [] : [pair];
    });
  }

  names(values: unknown, ids: ReadonlySet<string>): boolean {
    if (ids.size === 0) return false;
    for (const id of this.#mints(values).keys()) if (ids.has(id)) return true;
    return false;
  }

  /** {@link Shared} */
  known(taken: ReadonlySet<string> = new Set()): Named[] {
    const out = new Map<string, Map<string, Named>>();
    const add = (table: string, id: string, lineage: string | null | undefined): void => {
      if (typeof lineage === "string") Lineages.#slot(out, table).set(id, { table, id, lineage });
    };
    for (const [id, { table, lineage }] of this.#held.inserted)
      if (!taken.has(id)) add(table, id, lineage);
    for (const { table, id, localId } of this.#took) if (!taken.has(id)) add(table, id, localId);
    for (const [id, tables] of this.#ids)
      for (const [table, { read }] of tables) add(table, id, read);
    for (const [id, tables] of this.#ids)
      for (const [table, { lineage }] of tables) add(table, id, lineage);
    for (const [lineage, tables] of this.#ids)
      for (const [table, { hosted }] of tables)
        if (typeof hosted === "string") add(table, hosted, lineage);
    return [...out.values()].flatMap((ids) => [...ids.values()]);
  }

  /** {@link Behind} */
  number(table: string): number | undefined {
    if (!this.#numbers.has(table)) {
      const found = this.ctx.db.normalizeId(table, UNNUMBERED);
      this.#learn(table, found === null ? undefined : TableNumber.decode(found));
    }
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

  /** {@link Behind} */
  takes(table: string, id: string): boolean {
    return Minted.owner(id) === table || this.holds(table, id);
  }

  /** {@link Addressed} */
  address(
    id: GenericId<string>,
    tables: ReadonlySet<string>,
  ): [table?: string, id?: GenericId<string>] {
    const read = this.#tabled.get(id);
    if (read !== undefined && tables.has(read)) return [read, id];
    const number = TableNumber.decode(id);
    const named = number === undefined ? undefined : this.#tables.get(number);
    const hint =
      number === undefined || named !== undefined
        ? undefined
        : this.installation.numbered.get(number);
    const hinted =
      hint !== undefined && tables.has(hint) ? this.#addresses(hint, id, number) : undefined;
    if (hinted !== undefined) return hinted;
    for (const table of named === undefined ? tables : tables.has(named) ? [named] : []) {
      const found = this.#addresses(table, id, number);
      if (found !== undefined) return found;
    }
    return [];
  }

  #addresses(
    table: string,
    id: GenericId<string>,
    number: number | undefined,
  ): [table: string, id: GenericId<string>] | undefined {
    const known = this.#numbers.get(table);
    if (number !== undefined && known !== undefined && known !== number) return undefined;
    const found = this.ctx.db.normalizeId(table, id);
    if (found === null) return undefined;
    if (known === undefined) this.#learn(table, TableNumber.decode(found));
    if (number !== undefined) this.installation.numbered.set(number, table);
    return [table, found];
  }

  /** {@link Addressed} */
  learn(table: string, id: string): void {
    this.#tabled.set(id, table);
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

  /** {@link Shared}, {@link Inline} */
  given(values: unknown): { named: Named[]; deleted?: { table: string; rowId: string }[] } {
    const ids = new Set<string>();
    const walk = (held: unknown): void => {
      if (typeof held === "string") ids.add(held);
      else if (Array.isArray(held)) for (const item of held) walk(item);
      else for (const item of Object.values(record(held) ?? {})) walk(item);
    };
    walk(values);
    const out = new Map<string, Map<string, Named>>();
    const minted = (table: string, id: string, lineage: string): void => {
      const tabled = out.get(table) ?? new Map<string, Named>();
      out.set(table, tabled);
      tabled.set(id, { table, id, lineage });
    };
    const { replicated } = this.installation;
    for (const id of ids) {
      const hosted = this.#minted.get(id)?.id;
      const owner = hosted === undefined ? undefined : Minted.owner(id);
      if (owner !== undefined && hosted !== undefined) minted(owner, hosted, id);
      const inserted = this.#inserted.get(id);
      if (inserted !== undefined) minted(inserted.table, id, inserted.lineage);
      for (const [table, { hosted: found }] of this.#ids.get(id) ?? []) {
        if (!replicated.has(table)) continue;
        const lineage = this.#known(table, id);
        if (lineage !== undefined) minted(table, id, lineage);
        if (typeof found === "string") minted(table, found, id);
      }
    }
    const named = [...out.values()].flatMap((tabled) => [...tabled.values()]);
    const deleted = named.flatMap(({ table, id }) =>
      this.#deleted.get(table)?.has(id) === true ? [{ table, rowId: id }] : [],
    );
    return deleted.length === 0 ? { named } : { named, deleted };
  }

  /** {@link Shared} */
  learned(handed: readonly Named[], taken: ReadonlySet<string> = new Set()): Named[] {
    const given = new Map<string, Map<string, Set<string>>>();
    for (const { table, id, lineage } of handed) {
      const ids = Lineages.#slot(given, table);
      ids.set(id, (ids.get(id) ?? new Set<string>()).add(lineage));
    }
    const known = this.known(taken);
    const mapped = Lineages.#keyed(known);
    const selves = [...this.#ids].flatMap(([id, tables]) =>
      [...tables].flatMap(([table, { lineage }]) =>
        lineage !== null || mapped.get(table)?.has(id) === true ? [] : [{ table, id, lineage: id }],
      ),
    );
    return [...known, ...selves].filter(
      ({ table, id, lineage }) => given.get(table)?.get(id)?.has(lineage) !== true,
    );
  }

  /** {@link Shared} */
  hand(
    pairs: readonly Named[],
    numbers: readonly { table: string; number: number }[],
    deleted: readonly { table: string; rowId: string }[] = [],
  ): void {
    for (const { table, number } of numbers) this.#learn(table, number);
    for (const { table, rowId } of deleted) Lineages.#add(this.#deleted, table, rowId);
    for (const { table, id, lineage } of pairs) {
      if (lineage === id) {
        if (this.#of(table, id)?.lineage === undefined) this.#lineage(table, id, null);
        continue;
      }
      this.#find(table, lineage, id);
      this.#lineage(table, id, lineage);
    }
  }

  async bindFields<Field extends { table: string; rowId: string }>(
    fields: readonly Field[],
  ): Promise<Field[]> {
    const mints = this.#mints(fields.map(({ rowId }) => rowId));
    const local = this.#minted;
    const taken = (id: string): string | undefined => {
      const hosted = local.get(id);
      return hosted?.kind === "inserted" ? hosted.id : undefined;
    };
    for (const id of mints.keys()) if (taken(id) !== undefined) mints.delete(id);
    await this.#look([...mints.values()]);
    return fields.map((field) => {
      const minted = mints.get(field.rowId);
      const hosted =
        taken(field.rowId) ??
        (minted === undefined ? undefined : this.#hosted(minted.table, minted.lineage));
      return typeof hosted === "string" ? { ...field, rowId: hosted } : field;
    });
  }

  /** {@link Needed} */
  found<Row extends { table: string; rowId: string }>(rows: readonly Row[]): Row[] {
    return rows.flatMap((row) => {
      const table = Minted.owner(row.rowId);
      if (table === undefined) return [row];
      const hosted = this.#minted.get(row.rowId)?.id ?? this.#hosted(table, row.rowId);
      return typeof hosted === "string" ? [{ ...row, rowId: hosted }] : [];
    });
  }

  /** {@link Uninserted} */
  clear(): void {
    this.#inserting = undefined;
    for (const [table, unknown] of this.#unknowns) {
      for (const id of unknown) {
        const tables = this.#ids.get(id);
        const known = tables?.get(table);
        if (tables === undefined || known === undefined) continue;
        if (known.hosted === null) delete known.hosted;
        if (known.lineage === null) delete known.lineage;
        if (known.read === undefined && known.lineage === undefined && known.hosted === undefined)
          tables.delete(table);
        if (tables.size === 0) this.#ids.delete(id);
      }
    }
    this.#unknowns.clear();
  }

  #of(table: string, id: string): Known | undefined {
    return this.#ids.get(id)?.get(table);
  }

  #at(table: string, id: string): Known {
    const held = this.#of(table, id);
    if (held !== undefined) return held;
    const known: Known = {};
    Lineages.#slot(this.#ids, id).set(table, known);
    return known;
  }

  static #add(this: void, tables: Map<string, Set<string>>, table: string, id: string): void {
    const ids = tables.get(table) ?? new Set<string>();
    tables.set(table, ids);
    ids.add(id);
  }

  #hosted(table: string, lineage: string): string | null | undefined {
    return this.#of(table, lineage)?.hosted;
  }

  #find(table: string, lineage: string, id: string | null): void {
    this.#at(table, lineage).hosted = id;
    if (id === null) Lineages.#add(this.#unknowns, table, lineage);
  }

  #lineage(table: string, id: string, lineage: string | null): void {
    this.#at(table, id).lineage = lineage;
    if (lineage === null) Lineages.#add(this.#unknowns, table, id);
  }

  /** {@link Behind} */
  #missing(table: string, id: string): string | undefined {
    const number = this.number(table);
    if (number === undefined) return undefined;
    const internal = Hex.decode(hashValue(Domain.VALUE, id).slice(0, 32));
    if (internal === undefined) return undefined;
    const hosted = TableNumber.encode(number, internal);
    this.#hold(table, id, { id: hosted, kind: "behind" });
    return hosted;
  }

  #behind(table: string, id: string): string {
    return Minted.owner(id) === table && this.installation.replicated.has(table)
      ? (this.#missing(table, id) ?? id)
      : id;
  }

  #mints(held: unknown): Map<string, { table: string; lineage: string }> {
    const out = new Map<string, { table: string; lineage: string }>();
    for (const [id, table] of new Mentions(held).minted)
      if (this.installation.replicated.has(table)) out.set(id, { table, lineage: id });
    return out;
  }

  async #look(rows: readonly { table: string; lineage: string }[]): Promise<void> {
    const pending = new Map<string, Map<string, { table: string; lineage: string }>>();
    for (const row of rows)
      if (this.#hosted(row.table, row.lineage) === undefined && !this.#inserts(row.lineage))
        Lineages.#slot(pending, row.table).set(row.lineage, row);
    const asked = [...pending.values()].flatMap((at) => [...at.values()]);
    if (asked.length === 0) return;
    const found =
      this.rows.asks === true
        ? await this.ctx.runQuery(this.installation.component.rows.named, { rows: asked })
        : [];
    asked.forEach(({ table, lineage }, at) => {
      const named = found[at];
      this.#find(table, lineage, typeof named === "string" ? named : null);
      if (typeof named === "string") this.#lineage(table, named, lineage);
    });
  }

  #inserts(lineage: string): boolean {
    const inserting = this.#inserting;
    if (inserting === undefined) return false;
    inserting.ids ??= new Set(new Inserts(inserting.text).minted);
    return inserting.ids.has(lineage);
  }

  #references(table: string, field: string, value: unknown) {
    const walk = this.installation.walks.get(table);
    if (walk === undefined || value === undefined) return [];
    return this.#typed(walk.references({ [field]: value }));
  }

  #typed(references: readonly IdReference[]): { path: string; table: string; id: string }[] {
    return references.flatMap(({ path, tables, id }) => {
      const table = this.#owner(tables, id);
      return table === undefined ? [] : [{ path, table, id }];
    });
  }

  #owner(tables: readonly string[], id: string): string | undefined {
    if (tables.length === 1) return tables[0];
    const minted = Minted.owner(id);
    if (minted !== undefined && tables.includes(minted)) return minted;
    return tables.find((held) =>
      held === "_storage" || held === "_scheduled_functions"
        ? this.ctx.db.system.normalizeId(held, id) !== null
        : this.ctx.db.normalizeId(held, id) !== null,
    );
  }

  static #rewrite<T>(
    field: string,
    value: T,
    references: readonly { path: string; table: string; id: string }[],
    mapped: (reference: { table: string; id: string }) => string,
  ): T {
    const copy = Value.clone(value);
    const root: Record<string, T> = { [field]: copy };
    for (const reference of references) {
      const next = mapped(reference);
      if (next !== reference.id) new Pointer(reference.path).write(root, next);
    }
    return root[field] ?? copy;
  }
}
