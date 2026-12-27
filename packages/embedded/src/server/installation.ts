import { validatorText, valueText } from "../client/shown";
import { worded } from "../client/validate";
import { Loads } from "../component/loads";
import { ApplicationError } from "../lib/error";
import type { EmbeddedSchemaPlacements, StoreTables } from "../schema/define";
import type { SealedFieldDef, TableDef } from "../storage/types";
import type { ValidatorJSON } from "convex/values";
import type { Reserved } from "../../../../docs/spec/runtime/schema.yaml";
import type { Write } from "../../../../docs/spec/fields/hosted.yaml";
import type { EmbeddedComponent, MergeFields } from "./define";
import { Lookup } from "./lookup";
import type { Placements } from "./query";
import { Walk } from "../schema/id";
import type { Kind } from "../sequence/schema";
import { Kinds } from "./kinds";
import { EMBEDDED, Embedded } from "../schema/embedded";
import { type Located, type Pair, Pairs } from "../schema/pairs";
import type { Filed, Inline } from "../../../../docs/spec/fields/lineage.yaml";
import type { Projected, Unframed } from "../../../../docs/spec/sync/peers.yaml";
import type { Scope } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Deployment } from "../../../../docs/spec/mutations/replay.yaml";

export type Readers = NonNullable<StoreTables["tables"][number]["readers"]>;

export type Placed = Pick<EmbeddedSchemaPlacements, "replicatedTables" | "remoteTables">;

export interface Analyzed {
  readonly placements: EmbeddedSchemaPlacements;
  readonly placed: Placed;
  readonly names: readonly string[];
  table(name: string): TableDef | undefined;
  merged(name: string): Pick<TableDef, "mergeFields"> | undefined;
}

class Derived {
  readonly indexes: ReadonlyMap<string, ReadonlyMap<string, string[]>>;
  readonly mergeFields: MergeFields;
  readonly memberships: ReadonlyMap<string, Readers>;
  readonly sealed: ReadonlyMap<string, ReadonlyMap<string, SealedFieldDef>>;
  readonly kinds: ReadonlyMap<string, ReadonlyMap<string, Kind>>;
  readonly walks: ReadonlyMap<string, Walk>;
  #replicated: ReadonlySet<string> | undefined;
  #local: ReadonlySet<string> | undefined;
  #addressed: ReadonlySet<string> | undefined;
  #named: ReadonlySet<string> | undefined;
  #audienced: ReadonlySet<string> | undefined;

  constructor(private readonly schema: Analyzed) {
    const names = () => schema.names;
    this.indexes = new Lookup(names, (name) => {
      const table = schema.table(name);
      return table === undefined
        ? undefined
        : new Map(table.indexes.map((index) => [index.name, index.fields]));
    });
    const mergeFields = new Lookup(names, (name) => {
      const fields = schema.merged(name)?.mergeFields;
      return fields === undefined
        ? undefined
        : new Map(fields.map((field) => [field.field, field]));
    });
    this.mergeFields = mergeFields;
    this.memberships = new Lookup(names, (name) => schema.table(name)?.readers);
    this.sealed = new Lookup(names, (name) => {
      const fields = schema.table(name)?.sealedFields;
      return fields === undefined
        ? undefined
        : new Map(fields.map((declared) => [declared.field, declared]));
    });
    const kinds = new Lookup(names, (name) => {
      const fields = mergeFields.get(name);
      return fields === undefined
        ? undefined
        : new Map([...fields].map(([field, definition]) => [field, Kinds.encode(definition)]));
    });
    this.kinds = kinds;
    this.walks = new Lookup(names, (name) => {
      const table = schema.table(name);
      return table === undefined
        ? undefined
        : Walk.compile(table.document, { kind: "map", fields: [...(kinds.get(name) ?? [])] });
    });
  }

  get placements(): EmbeddedSchemaPlacements {
    return this.schema.placements;
  }

  /** {@link Filed} */
  get named(): ReadonlySet<string> {
    this.#named ??= new Set(
      this.tableNames.flatMap((table) => {
        const fields = this.mergeFields.get(table);
        if (fields === undefined) return [];
        return Walk.tables(this.schema.table(table)?.document, fields);
      }),
    );
    return this.#named;
  }

  /** {@link Projected} */
  get audienced(): ReadonlySet<string> {
    this.#audienced ??= new Set(
      this.tableNames.flatMap((table) => this.memberships.get(table)?.table ?? []),
    );
    return this.#audienced;
  }

  private get tableNames(): string[] {
    return this.schema.placed.replicatedTables;
  }

  /** {@link Deployment} */
  get replicated(): ReadonlySet<string> {
    this.#replicated ??= new Set(this.tableNames);
    return this.#replicated;
  }

  /** {@link Deployment} */
  get local(): ReadonlySet<string> {
    this.#local ??= new Set(this.placements.localTables);
    return this.#local;
  }

  /** {@link Deployment} */
  get addressed(): ReadonlySet<string> {
    this.#addressed ??= new Set([...this.tableNames, ...this.schema.placed.remoteTables]);
    return this.#addressed;
  }
}

export class Installation {
  readonly component: EmbeddedComponent;
  readonly manifest: Placements | undefined;
  readonly loads: Loads;
  readonly #schema: Analyzed;
  #derived: Derived | undefined;
  /** {@link Addressed}; docs/spec/principles.yaml, Cost */
  readonly numbered = new Map<number, string>();

  constructor({
    component,
    manifest,
    schema,
    contexts,
  }: {
    component: EmbeddedComponent;
    manifest?: Placements | undefined;
    schema: Analyzed;
    contexts?: Readonly<Record<string, number>> | undefined;
  }) {
    this.component = component;
    this.manifest = manifest;
    this.loads = contexts === undefined ? Loads.NONE : new Loads(contexts);
    this.#schema = schema;
  }

  private get derived(): Derived {
    this.#derived ??= new Derived(this.#schema);
    return this.#derived;
  }

  /** {@link Deployment} */
  get replicated(): ReadonlySet<string> {
    return this.derived.replicated;
  }

  /** {@link Reserved} */
  document(table: string): ValidatorJSON | undefined {
    const document = this.#schema.table(table)?.document;
    if (document?.type !== "object") return document;
    const { [EMBEDDED]: _reserved, ...fields } = document.value;
    return { ...document, value: fields };
  }

  /** {@link Deployment} */
  get local(): ReadonlySet<string> {
    return this.derived.local;
  }

  /** {@link Deployment} */
  get addressed(): ReadonlySet<string> {
    return this.derived.addressed;
  }

  get mergeFields(): MergeFields {
    return this.derived.mergeFields;
  }

  get memberships(): ReadonlyMap<string, Readers> {
    return this.derived.memberships;
  }

  get audiences(): Readonly<Record<string, string>> {
    return this.derived.placements.audiences;
  }

  /** {@link Scope} */
  get scopes(): Readonly<Record<string, string>> {
    return this.derived.placements.scopes;
  }

  /** {@link Projected} */
  get audienced(): ReadonlySet<string> {
    return this.derived.audienced;
  }

  /** {@link Projected} */
  /** {@link Reserved} */
  claims(table: string, value: Readonly<Record<string, unknown>>): boolean {
    return (
      value[EMBEDDED] !== undefined &&
      this.replicated.has(table) &&
      this.document(table) !== undefined
    );
  }

  /** {@link Reserved} */
  reservation(
    table: string,
    value: Readonly<Record<string, unknown>>,
    current: Readonly<Record<string, unknown>> = {},
  ): ApplicationError {
    const { _id, _creationTime, [EMBEDDED]: _reserved, ...kept } = current;
    const document = this.document(table);
    return new ApplicationError(
      worded.document(table)(
        `Object contains extra field \`${EMBEDDED}\` that is not in the validator.\n\nObject: ${valueText({ ...kept, ...value })}\nValidator: ${document === undefined ? "v.object({})" : validatorText(document)}`,
      ),
    );
  }

  /** {@link Write} */
  plain(table: string): boolean {
    return (
      (this.mergeFields.get(table)?.size ?? 0) === 0 &&
      (this.sealed.get(table)?.size ?? 0) === 0 &&
      this.walks.get(table) === undefined &&
      !this.memberships.has(table) &&
      !this.roomed(table)
    );
  }

  roomed(table: string): boolean {
    return this.audiences[table] !== undefined || this.derived.audienced.has(table);
  }

  /** {@link Projected}, {@link Inline} */
  room(
    table: string,
    rowId: string,
    row: Record<string, unknown> | undefined,
    embedded: Embedded = Embedded.decode(row),
  ): unknown {
    const known = this.known(table, row, embedded);
    return known === undefined ? rowId : known.room;
  }

  /** {@link Projected}, {@link Unframed} */
  known(
    table: string,
    row: Record<string, unknown> | undefined,
    embedded: Embedded,
  ): { room: unknown } | undefined {
    const field = this.audiences[table];
    if (field !== undefined) {
      const named = row?.[field];
      return { room: typeof named === "string" ? embedded.paired(named) : named };
    }
    if (!this.derived.audienced.has(table)) return { room: undefined };
    return embedded.lineage === undefined ? undefined : { room: embedded.lineage };
  }

  /** {@link Inline} */
  stray(
    table: string,
    row: Record<string, unknown> | undefined,
    embedded: Embedded,
  ): string | undefined {
    const field = this.audiences[table];
    const named = field === undefined ? undefined : row?.[field];
    return typeof named === "string" && embedded.paired(named) === undefined ? named : undefined;
  }

  /** {@link Inline} */
  refs(table: string, row: unknown, pairs: Pairs): Referenced {
    if (pairs.empty) return { named: [], packed: Pairs.NONE };
    const found = new Map<string, Located>();
    const held = (id: string) => {
      if (found.has(id)) return true;
      const located = pairs.located(id);
      if (located === undefined || located.pair.lineage === id) return false;
      found.set(id, located);
      return true;
    };
    const references = this.walks.get(table)?.references(row, held) ?? [];
    const kept = new Map<string, Located>();
    const named = references.flatMap(({ path, tables, id }) => {
      const located = found.get(id);
      if (located === undefined || !tables.includes(located.pair.table)) return [];
      kept.set(id, located);
      return [{ ...located.pair, path }];
    });
    return { named, packed: pairs.refs(kept.values()) };
  }

  get sealed(): ReadonlyMap<string, ReadonlyMap<string, SealedFieldDef>> {
    return this.derived.sealed;
  }

  /** docs/spec/principles.yaml, Cost: the sealed declarations a write of `written` to a row
   * holding `rows` concerns, each written field's and, under a written audience, each field the row
   * holds; no other declaration is visited. */
  concerned(
    table: string,
    written: Iterable<string>,
    ...rows: readonly (Record<string, unknown> | null)[]
  ): readonly SealedFieldDef[] {
    const sealed = this.sealed.get(table);
    if (sealed === undefined) return [];
    const named = new Set(written);
    const out: SealedFieldDef[] = [];
    for (const name of new Set([...named, ...rows.flatMap((row) => Object.keys(row ?? {}))])) {
      const declared = sealed.get(name);
      if (declared !== undefined && (named.has(declared.field) || named.has(declared.audience)))
        out.push(declared);
    }
    return out;
  }

  get kinds(): ReadonlyMap<string, ReadonlyMap<string, Kind>> {
    return this.derived.kinds;
  }

  get placements(): EmbeddedSchemaPlacements {
    return this.derived.placements;
  }

  get indexes(): ReadonlyMap<string, ReadonlyMap<string, string[]>> {
    return this.derived.indexes;
  }

  get walks(): ReadonlyMap<string, Walk> {
    return this.derived.walks;
  }

  /** {@link Filed} */
  get named(): ReadonlySet<string> {
    return this.derived.named;
  }
}
/** {@link Inline} */
export interface Referenced {
  readonly named: readonly (Pair & { readonly path: string })[];
  readonly packed: Pairs;
}
