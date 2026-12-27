import type {
  GenericDataModel,
  GenericDatabaseReader,
  GenericDocument,
  PaginationResult,
} from "convex/server";
import type { GenericId, Infer } from "convex/values";

import { Value } from "../client/value";
import { Cells } from "../lib/cells";
import { Minted } from "../lib/minted";
import { record } from "../lib/record";
import type { Usage } from "../lib/limit";
import { DocumentSize } from "../lib/size";
import { Rows } from "../lib/rows";
import { fieldValue } from "../schema/field";
import { Asked } from "./asked";
import { Described } from "./described";
import { Position } from "./position";
import type { Range } from "./range";
import { Reads } from "./reads";
import { TableNumber } from "../lib/table";
import type { rowAtValidator, standValidator, withheldValidator } from "../lib/read";
import { ensureReplicatedTable } from "../schema/define";
import { Hex } from "../lib/digest";
import { UnitRow } from "../component/unitrow";
import { EMBEDDED, Embedded } from "../schema/embedded";
import { pointerPart } from "../schema/id";
import type { Installation } from "./installation";
import type { Lineages } from "./lineage";
import { Scan } from "./scan";
import type { Watched } from "./watched";
import { root } from "../schema/disclosure";
import type {
  Abreast,
  Caller,
  Lean,
  Projected,
  Stand as StandLaw,
  Unreturned,
} from "../../../../docs/spec/sync/pages.yaml";
import type {
  Housed,
  Scope,
  Superseded as SupersededLaw,
} from "../../../../docs/spec/sync/peers.yaml";
import type { Replicas } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Rows as FileRows } from "../../../../docs/spec/files/hosted.yaml";
import type { Inline } from "../../../../docs/spec/fields/lineage.yaml";

type Mark = Infer<ReturnType<typeof withheldValidator>>;

/** docs/spec/sync/retention.yaml, Revisions */
const REVISIONS = "__e_revisions";

/** {@link Unreturned} */
export type Found = "id" | "unique" | "scan";

/** {@link Unreturned} */
const joined = (held: Mark | undefined, found: Mark | Found | undefined): Mark | undefined =>
  found === undefined || found === "id"
    ? held
    : held === undefined || held === found
      ? found
      : "both";
type RowAt = Infer<ReturnType<typeof rowAtValidator>>;
type Stand = Infer<ReturnType<typeof standValidator>>;

/** {@link Abreast} */
export interface Held {
  readonly table: string;
  readonly rowId: string;
  readonly row: GenericDocument;
  readonly embedded: Embedded;
}

/** {@link StandLaw} */
export interface Source {
  readonly index: string;
  readonly range: Range;
  readonly filtered: boolean;
  /** docs/spec/sync/peers.yaml, Superseded */
  readonly read?: readonly string[];
}

/** {@link StandLaw} */
interface Cursored {
  readonly table: string;
  readonly fields: string[];
  readonly rows: string[];
}

interface Noted {
  readonly table: string;
  readonly keys: string[];
  readonly row: GenericDocument;
  readonly held: GenericDocument;
  readonly mark: Mark | undefined;
}

interface Placed {
  readonly id: string;
  readonly path: string;
  readonly noted: Noted;
  /** {@link Projected} */
  readonly keys: string[] | undefined;
}

/** {@link Unreturned} */
export class Reader implements GenericDatabaseReader<GenericDataModel> {
  readonly #rows = new Map<string, Noted>();
  /** {@link Replicas} */
  readonly #revisions = new Map<string, Noted>();
  readonly #minted = new Map<string, Cursored>();
  #missed: Mark | undefined;
  #paged: Partial<Usage> = {};
  /** docs/spec/fields/disclosure.yaml, Returned */
  readonly #read = new Cells();
  /** {@link FileRows} */
  readonly asked = new Asked();

  constructor(
    private readonly db: GenericDatabaseReader<GenericDataModel>,
    readonly installation: Installation,
    private readonly lineages: () => Lineages,
    /** {@link Scope} */
    private readonly scoped: Rows<true>,
    /** {@link Caller} */
    private readonly answering = true,
    /** {@link SupersededLaw} */
    private readonly watched?: Watched,
  ) {}

  /** {@link SupersededLaw} */
  get watching(): boolean {
    return this.watched !== undefined;
  }

  /** {@link SupersededLaw} */
  handed(row: GenericDocument): GenericDocument {
    this.watched?.hand(row);
    return row;
  }

  get system(): GenericDatabaseReader<GenericDataModel>["system"] {
    return new Described(this.db.system, this.asked);
  }

  normalizeId<T extends string>(table: T, id: string): GenericId<T> | null {
    if (!table.startsWith("_")) ensureReplicatedTable(this.installation.replicated, table);
    return this.db.normalizeId(table, id);
  }

  async get(
    ...address: [id: GenericId<string>] | [table: string, id: GenericId<string>]
  ): Promise<GenericDocument | null> {
    if (address.length === 1) {
      const [given] = address;
      // docs/spec/runtime/dispatch.yaml, Located
      if (Minted.owner(given) === undefined && TableNumber.decode(given) === undefined) {
        return await this.db.get(given);
      }
      const [table, id] = this.lineages().address(given, this.installation.addressed);
      return table === undefined || id === undefined ? null : await this.get(table, id);
    }
    const [table, id] = address;
    ensureReplicatedTable(this.installation.replicated, table);
    const row = await this.db.get(table, id);
    return row === null ? null : this.handed(this.note(table, row, "id"));
  }

  query(table: string): ReturnType<GenericDatabaseReader<GenericDataModel>["query"]> {
    ensureReplicatedTable(this.installation.replicated, table);
    return new Scan(this, table, this.db.query(table));
  }

  /** {@link Unreturned} */
  note(
    table: string,
    held: GenericDocument,
    found: Found,
    met?: () => readonly string[],
  ): GenericDocument {
    let row = held;
    if (Object.hasOwn(held, EMBEDDED)) {
      const { [EMBEDDED]: _kept, ...rest } = held;
      row = rest;
    }
    if (this.answering && typeof row._id === "string") {
      this.#rows.set(row._id, {
        table,
        keys: Object.keys(row).sort(),
        row: Value.clone(row),
        held,
        mark: joined(this.#rows.get(row._id)?.mark, found),
      });
      row = this.#lent(table, row._id, row);
    }
    const { watched } = this;
    if (watched === undefined || typeof row._id !== "string") return row;
    if (!watched.every && !this.installation.roomed(table)) return row;
    for (const field of met?.() ?? []) watched.field(table, row._id, root(field));
    return watched.row(table, row._id, row);
  }

  /** {@link Unreturned}, {@link Replicas} */
  revised(path: string, result: unknown): void {
    if (path.endsWith("/rev/get")) this.#revision(result, "unique");
    else if (path.endsWith("/rev/scoped")) this.#revision(result, "scan");
    else {
      const handed = path.endsWith("/rev/list")
        ? record(result)?.page
        : path.endsWith("/rev/newest")
          ? result
          : undefined;
      if (Array.isArray(handed)) for (const revision of handed) this.#revision(revision, "scan");
    }
  }

  #revision(revision: unknown, found: Found): void {
    if (revision === null || revision === undefined) return;
    const row: GenericDocument = {};
    for (const [key, value] of Object.entries(Value.object(revision)))
      if (value !== undefined) row[key] = Value.clone(value);
    const id = row.revId;
    if (typeof id !== "string") return;
    this.#revisions.set(id, {
      table: REVISIONS,
      keys: Object.keys(row).sort(),
      row,
      held: {},
      mark: joined(this.#revisions.get(id)?.mark, found),
    });
  }

  /** docs/spec/fields/disclosure.yaml, Returned */
  #lent(table: string, id: string, row: GenericDocument): GenericDocument {
    const tops = [...this.#collaborative(table)].filter((top) => Object.hasOwn(row, top));
    if (tops.length === 0) return row;
    const lent: GenericDocument = { ...row };
    for (const top of tops) {
      const value = lent[top];
      Object.defineProperty(lent, top, {
        enumerable: true,
        configurable: true,
        get: () => {
          this.#read.add(table, id, top);
          return value;
        },
        set: (next: unknown) => {
          Object.defineProperty(lent, top, {
            value: next,
            enumerable: true,
            configurable: true,
            writable: true,
          });
        },
      });
    }
    return lent;
  }

  #collaborative(table: string): ReadonlySet<string> {
    return new Set([...(this.installation.mergeFields.get(table)?.keys() ?? [])].map(root));
  }

  /** {@link StandLaw} */
  paginated(
    table: string,
    { index, range, filtered }: Source,
    page: PaginationResult<GenericDocument>,
  ): void {
    if (!this.answering) return;
    let bytesRead = 0;
    for (const row of page.page) bytesRead += DocumentSize.value(row);
    this.#paged = { documentsRead: page.page.length, bytesRead, databaseQueries: 1 };
    const fields = new Reads(this.installation.indexes).fields(table, index, range);
    const rows = page.page.flatMap(({ _id }) => (typeof _id === "string" ? [_id] : []));
    this.#minted.set(page.continueCursor, { table, fields, rows });
    if (typeof page.splitCursor === "string")
      this.#minted.set(page.splitCursor, {
        table,
        fields,
        rows: filtered ? [] : rows.slice(0, Math.floor(rows.length / 2) + 1),
      });
  }

  /** docs/spec/runtime/limits/transactions.yaml, Query */
  get paged(): Partial<Usage> {
    return this.#paged;
  }

  /** {@link Unreturned} */
  missed(found: Found): void {
    this.#missed = joined(this.#missed, found);
  }

  /** {@link Unreturned}, {@link Projected}, {@link StandLaw} */
  returned(result: unknown): {
    rows: RowAt[];
    withheld: Mark | undefined;
    held: Held[];
    stand: Stand[];
  } {
    const found: Placed[] = [];
    const whole = new Set<string>();
    const cursors = new Set<string>();
    this.#walk(result, [], found, whole, cursors);
    const held: Held[] = [];
    for (const rowId of whole) {
      const noted = this.#rows.get(rowId);
      if (noted !== undefined)
        held.push({
          table: noted.table,
          rowId,
          row: noted.row,
          embedded: Embedded.decode(noted.held),
        });
    }
    let withheld = this.#missed;
    for (const handed of [this.#rows, this.#revisions])
      for (const [id, noted] of handed) if (!whole.has(id)) withheld = joined(withheld, noted.mark);
    return {
      rows: found.filter(({ id }) => whole.has(id)).map((each) => this.#at(each)),
      withheld,
      held,
      stand: Array.from(cursors, (cursor) => this.#stand(cursor, whole)),
    };
  }

  /** {@link StandLaw} */
  #stand(cursor: string, whole: ReadonlySet<string>): Stand {
    const minted = this.#minted.get(cursor);
    const last = minted?.rows.findLast((id) => whole.has(id));
    const row = last === undefined ? undefined : this.#rows.get(last)?.row;
    const position =
      minted === undefined || row === undefined
        ? undefined
        : new Position(minted.fields.map((field) => fieldValue(row, field)));
    return { cursor, at: Position.handed(cursor, position) };
  }

  #walk(
    value: unknown,
    path: (string | number)[],
    found: Placed[],
    whole: Set<string>,
    cursors: Set<string>,
  ): void {
    if (typeof value === "string" && this.#minted.has(value)) cursors.add(value);
    const descend = (child: unknown, step: string | number): void => {
      path.push(step);
      this.#walk(child, path, found, whole, cursors);
      path.pop();
    };
    if (Array.isArray(value)) {
      for (const [at, child] of value.entries()) descend(child, at);
      return;
    }
    const fields = record(value);
    if (fields === undefined || value instanceof ArrayBuffer) return;
    /** {@link Projected}: the row's splice last, so a key both hold reads as the row's. */
    for (const [id, handed] of [
      [fields.revId, this.#revisions],
      [fields._id, this.#rows],
    ] as const) {
      const noted = typeof id === "string" ? handed.get(id) : undefined;
      if (typeof id !== "string" || noted === undefined) continue;
      const collaborative = this.#collaborative(noted.table);
      const kept = noted.keys.filter(
        (key) =>
          Object.hasOwn(fields, key) &&
          Value.equal(fields[key], noted.row[key]) &&
          (!collaborative.has(key) || this.#read.has(noted.table, id, key)),
      );
      const complete = kept.length === noted.keys.length;
      if (complete) whole.add(id);
      found.push({
        id,
        path: path.map((step) => `/${pointerPart(String(step))}`).join(""),
        noted,
        keys: complete && Object.keys(fields).length === kept.length ? undefined : kept,
      });
    }
    for (const key in fields) descend(fields[key], key);
  }

  /** {@link Lean}, {@link Housed}, {@link Inline} */
  #at({ id, path, noted, keys }: Placed): RowAt {
    const { table, row, held } = noted;
    const at: RowAt = { path, table, ...(keys === undefined ? {} : { keys }) };
    if (keys !== undefined && keys.length < noted.keys.length) return at;
    if (!Object.hasOwn(held, EMBEDDED)) return at;
    const embedded = Embedded.decode(held);
    const { shown, held: units, pairs, lineage } = embedded;
    if (shown !== undefined) at.embedded = shown;
    if (lineage !== undefined) at.lineage = lineage;
    if (units !== undefined && this.#stands(table, id, row, embedded)) at.units = units;
    const refs = this.installation.refs(table, row, pairs).packed.bytes;
    if (refs.byteLength > 0) at.refs = refs;
    return at;
  }

  /** {@link Housed} */
  #stands(table: string, id: string, row: GenericDocument, embedded: Embedded): boolean {
    if (!this.installation.roomed(table) && !this.scoped.has(table, id)) return false;
    if (this.installation.audiences[table] === undefined) return true;
    const room = this.installation.room(table, id, row, embedded);
    return (
      typeof room === "string" &&
      embedded.room !== undefined &&
      Hex.encode(new Uint8Array(UnitRow.room(room))) === Hex.encode(new Uint8Array(embedded.room))
    );
  }
}
