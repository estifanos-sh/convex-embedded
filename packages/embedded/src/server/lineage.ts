import type {
  GenericDataModel,
  GenericDocument,
  GenericMutationCtx,
  GenericQueryCtx,
} from "convex/server";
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
import { Embedded } from "../schema/embedded";
import { Mentions } from "../component/sequenced/mentions";
import { claimedEnvelope, claimedMints, type Envelope } from "../component/sequenced/claim";
import type {
  Filed,
  Lineage,
  Rendered,
  Respelled,
  Shared,
  Unhosted,
} from "../../../../docs/spec/fields/lineage.yaml";
import type { Behind, Spelled } from "../../../../docs/spec/storage/ids.md";
import type { Claim as ClaimLaw } from "../../../../docs/spec/mutations/admission.yaml";
import type { Addressed, Calls, Runs } from "../../../../docs/spec/mutations/replay.yaml";
import type { Reads as Needed } from "../../../../docs/spec/fields/log.yaml";
import type {
  Uninserted,
  Row as RowLaw,
  Carried,
  Inline,
} from "../../../../docs/spec/fields/lineage.yaml";

/** {@link Carried}, {@link Behind} */
interface Hosted {
  readonly id: string;
  readonly kind: "inserted" | "behind";
}

/** {@link Inline} */
interface Rows {
  get(table: string, id: GenericId<string>): Promise<GenericDocument | null>;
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
  readonly #read = new Map<string, string>();
  readonly #found = new Map<string, string | null>();
  readonly #lineaged = new Map<string, string | null>();
  readonly #unfound = new Set<string>();
  readonly #unlineaged = new Set<string>();
  readonly #numbers = new Map<string, number | undefined>();
  /** {@link Addressed} */
  readonly #tabled = new Map<string, string>();
  readonly #tables = new Map<number, string>();
  readonly #expected: { table: string; id: string }[] = [];
  /** {@link Calls} */
  #inserting: { readonly text: string; ids?: ReadonlySet<string> } | undefined;
  /** {@link Inline} */
  #minting: ReadonlyMap<string, readonly string[]> = new Map();
  /** {@link Inline} */
  readonly #filed = new Map<string, string>();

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

  /** {@link Carried} */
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
    for (const { table, localId } of new Inserts(inserts).entries()) {
      const held = minting.get(table);
      if (held === undefined) minting.set(table, [localId]);
      else held.push(localId);
    }
    this.#minting = minting;
  }

  /** {@link Inline} */
  minted(table: string, place: number): string | undefined {
    return this.#minting.get(table)?.[place];
  }

  /** {@link Inline} */
  filed(table: string, id: string, lineage: string): void {
    this.#filed.set(`${table}\u0000${id}`, lineage);
  }

  /** {@link Inline} */
  async refs(
    table: string,
    value: Record<string, unknown>,
    kept: (path: string, id: string) => string | undefined = () => undefined,
  ): Promise<Record<string, string>> {
    const walk = this.installation.walks.get(table);
    const references = (walk === undefined ? [] : this.#typed(walk.references(value))).filter(
      ({ table: owner }) => this.installation.tableNames.includes(owner),
    );
    const refs: Record<string, string> = {};
    for (const { path, table: owner, id } of references) {
      const lineage = kept(path, id) ?? (await this.lineage(owner, id));
      if (lineage !== id) refs[path] = lineage;
    }
    return refs;
  }

  /** {@link Inline} */
  referenced(row: GenericDocument | null, path: string, id: string): string {
    return Embedded.decode(row).refs[path] ?? id;
  }

  /** {@link Inline} */
  async lineage(table: string, id: string): Promise<string> {
    const known = this.#known(table, id);
    if (known !== undefined) return known;
    const normalized = this.ctx.db.normalizeId(table, id);
    const row = normalized === null ? null : await this.rows.get(table, normalized);
    const lineage = row === null ? undefined : Embedded.decode(row).lineage;
    this.#lineage(`${table}\u0000${id}`, lineage === undefined || lineage === id ? null : lineage);
    return lineage ?? id;
  }

  #known(table: string, id: string): string | undefined {
    const key = `${table}\u0000${id}`;
    const lineaged = this.#lineaged.get(key);
    return (
      this.#filed.get(key) ??
      this.insertion(table, id) ??
      this.#read.get(key) ??
      (lineaged === undefined ? undefined : (lineaged ?? id))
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
    const found = await this.#look([...pending.values()]);
    const looked = new Map<string, string>();
    for (const [id, { table }] of pending) {
      const named = found.get(`${table}\u0000${id}`) ?? this.#missing(table, id);
      if (typeof named === "string") looked.set(id, named);
    }
    const hosted = new Map<string, string>();
    for (const id of mints.keys()) {
      const named = looked.get(id) ?? this.#minted.get(id)?.id;
      if (named !== undefined) hosted.set(id, named);
    }
    return record(new Mentions(args).respell(hosted)) ?? args;
  }

  /** {@link ClaimLaw} {@link Behind} */
  async claimed(envelope: Envelope): Promise<Envelope> {
    const minted = [...claimedMints(envelope)].map(([lineage, table]) => ({ table, lineage }));
    const unseen = minted.filter(
      ({ table, lineage }) =>
        !this.#found.has(`${table}\u0000${lineage}`) &&
        this.#minted.get(lineage)?.kind !== "inserted",
    );
    if (unseen.length > 0) await this.#look(unseen);
    const hosted = new Map<string, string>();
    for (const { table, lineage } of minted) {
      const found = this.#found.get(`${table}\u0000${lineage}`);
      const held = this.#minted.get(lineage);
      const named =
        typeof found === "string" ? found : held?.kind === "inserted" ? held.id : undefined;
      if (named !== undefined) hosted.set(lineage, named);
    }
    return claimedEnvelope(envelope, hosted);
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
      return this.insertion(owner, id) ?? this.#read.get(key) ?? this.#lineaged.get(key) ?? id;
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

  /** {@link RowLaw} */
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
              this.insertion(owner, id) === undefined &&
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
      return this.insertion(owner, id) ?? this.#read.get(key) ?? this.#lineaged.get(key) ?? id;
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
        const hosted =
          local.get(id)?.id ?? found.get(`${owner}\u0000${id}`) ?? this.#behind(owner, id);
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

  /** {@link Respelled} */
  spelled(id: string): string | undefined {
    const table = Minted.owner(id);
    const found = table === undefined ? undefined : this.#found.get(`${table}\u0000${id}`);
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

  /** {@link Runs} */
  asked(values: unknown, inserting: string, behind: ReadonlySet<string> = new Set()): Span[] {
    const rows = [...this.#mints(values).values()];
    if (
      rows.every(
        ({ table, lineage }) => this.#found.has(`${table}\u0000${lineage}`) || behind.has(lineage),
      )
    )
      return [];
    const own = new Set(new Inserts(inserting).minted);
    const { pending, held } = this.#split(
      rows,
      (lineage) => own.has(lineage) || behind.has(lineage),
    );
    return pending.length === 0 ? [] : Minting.spans(pending, held);
  }

  /** {@link Shared} */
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
    if (!this.#numbers.has(table)) this.#learn(table, new Numbers(this.ctx.db).read(table));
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

  /** {@link Addressed} */
  address(
    id: GenericId<string>,
    tables: ReadonlySet<string>,
  ): [table?: string, id?: GenericId<string>] {
    const read = this.#tabled.get(id);
    if (read !== undefined && tables.has(read)) return [read, id];
    const number = TableNumber.decode(id);
    const named = number === undefined ? undefined : this.#tables.get(number);
    for (const table of named === undefined ? tables : tables.has(named) ? [named] : []) {
      const known = this.#numbers.get(table);
      if (number !== undefined && known !== undefined && known !== number) continue;
      const found = this.ctx.db.normalizeId(table, id);
      if (found === null) continue;
      if (known === undefined) this.#learn(table, TableNumber.decode(found));
      return [table, found];
    }
    return [];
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

  /** {@link Rendered} */
  answered(cuts: readonly Cut[], named: readonly Named[]): void {
    const pairs = new Map(named.map(({ table, id, lineage }) => [`${table}\u0000${lineage}`, id]));
    for (const { table, lineage } of Minting.minting(Minting.values(cuts)).values()) {
      const id = pairs.get(`${table}\u0000${lineage}`) ?? null;
      this.#find(`${table}\u0000${lineage}`, id);
      if (id !== null) this.#lineage(`${table}\u0000${id}`, lineage);
    }
  }

  /** {@link Shared} */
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
      if (owner === undefined && id.length > LIMITS.longestId) continue;
      const hosted = this.#minted.get(id)?.id;
      if (owner !== undefined && hosted !== undefined) minted(owner, hosted, id);
      for (const table of this.installation.walks.keys()) {
        const key = `${table}\u0000${id}`;
        const lineage = this.insertion(table, id) ?? this.#read.get(key) ?? this.#lineaged.get(key);
        if (lineage !== undefined) minted(table, id, lineage ?? id);
        const found = this.#found.get(key);
        if (typeof found === "string") minted(table, found, id);
      }
    }
    return [...out.values()];
  }

  /** {@link Shared} */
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

  /** {@link Shared} */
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
    const local = this.#minted;
    const taken = (id: string): string | undefined => {
      const hosted = local.get(id);
      return hosted?.kind === "inserted" ? hosted.id : undefined;
    };
    for (const id of mints.keys()) if (taken(id) !== undefined) mints.delete(id);
    const found = await this.#look([...mints.values()]);
    return fields.map((field) => {
      const minted = mints.get(field.rowId);
      const hosted =
        taken(field.rowId) ??
        (minted === undefined ? undefined : found.get(`${minted.table}\u0000${minted.lineage}`));
      return typeof hosted === "string" ? { ...field, rowId: hosted } : field;
    });
  }

  /** {@link Needed} */
  found<Row extends { table: string; rowId: string }>(rows: readonly Row[]): Row[] {
    return rows.flatMap((row) => {
      const table = Minted.owner(row.rowId);
      if (table === undefined) return [row];
      const hosted =
        this.#minted.get(row.rowId)?.id ?? this.#found.get(`${table}\u0000${row.rowId}`);
      return typeof hosted === "string" ? [{ ...row, rowId: hosted }] : [];
    });
  }

  /** {@link Uninserted} */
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

  /** {@link Behind} */
  #missing(table: string, id: string): string | undefined {
    const number = this.number(table);
    if (number === undefined) return undefined;
    const internal = new Uint8Array(16);
    Minted.decode(id)?.pack(internal, 0);
    const hosted = TableNumber.encode(number, internal);
    this.#hold(table, id, { id: hosted, kind: "behind" });
    return hosted;
  }

  #behind(table: string, id: string): string {
    return Minted.owner(id) === table && this.installation.tableNames.includes(table)
      ? (this.#missing(table, id) ?? id)
      : id;
  }

  #mints(held: unknown): Map<string, { table: string; lineage: string }> {
    const out = new Map<string, { table: string; lineage: string }>();
    for (const [id, table] of new Mentions(held).minted)
      if (this.installation.tableNames.includes(table)) out.set(id, { table, lineage: id });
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

  /** {@link Shared} */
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
    const copy = Value.clone(value);
    const root: Record<string, T> = { [field]: copy };
    for (const reference of references) {
      const next = mapped(reference);
      if (next !== reference.id) new Pointer(reference.path).write(root, next);
    }
    return root[field] ?? copy;
  }
}
