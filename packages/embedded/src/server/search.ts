import {
  createFunctionHandle,
  type GenericDocument,
  makeFunctionReference,
  type PaginationResult,
} from "convex/server";
import type { Value as ConvexValue } from "convex/values";

import type { StoreTables } from "../schema/define";
import { root } from "../schema/disclosure";
import type { Installation } from "./installation";
import type { Written } from "./writes";

/**
 * Where a searched collaborative text's versions go (docs/laws/search.md, Hosted versions): the
 * application's generated internal mutations (`bundler/generated.ts`), the module the bundler
 * writes beside its schema, and the row and field they write. The component writes a version
 * through `version` in each placement that moves the text, and deletes them through `retire`, so a
 * field takes the handles when it starts, and a row's delete hands them to the settlement it owes.
 */
export class SearchCopy {
  /** The generated module's name; one dot only, so the Convex CLI deploys it. */
  static readonly MODULE = "embeddedSearch";
  static readonly #VERSION = makeFunctionReference<"mutation">(`${SearchCopy.MODULE}:version`);
  static readonly #RETIRE = makeFunctionReference<"mutation">(`${SearchCopy.MODULE}:retire`);
  /** A page of a versions search on a stale view, which a mutation's search reads. */
  static readonly HITS = makeFunctionReference<
    "query",
    {
      table: string;
      index: string;
      field: string;
      query: string;
      filters: readonly { field: string; value: ConvexValue | undefined }[];
      cursor: string | null;
      numItems: number;
    },
    { snap: bigint } & PaginationResult<GenericDocument>
  >(`${SearchCopy.MODULE}:hits`);

  #handles: Promise<{ version: string; retire: string }> | undefined;

  constructor(private readonly installation: Installation) {}

  /** The collaborative texts a search index names, by table: the fields that take versions. */
  static searched(this: void, { tables }: StoreTables): Map<string, Set<string>> {
    return new Map(
      tables.map((table) => {
        const merge = new Set(table.mergeFields?.map(({ field }) => field));
        return [
          table.name,
          new Set(
            (table.searchIndexes ?? []).flatMap(({ fields: [field] }) =>
              field !== undefined && merge.has(field) ? [field] : [],
            ),
          ),
        ];
      }),
    );
  }

  /**
   * The search indexes naming a collaborative text, by table, each with the text it names: a
   * search through one reads the text's versions (docs/laws/search.md, rule R).
   */
  static indexes(this: void, { tables }: StoreTables): Map<string, Map<string, string>> {
    return new Map(
      tables.map((table) => {
        const merge = new Set(table.mergeFields?.map(({ field }) => field));
        return [
          table.name,
          new Map(
            (table.searchIndexes ?? []).flatMap(({ name, fields: [field] }) =>
              field !== undefined && merge.has(field) ? [[name, field] as const] : [],
            ),
          ),
        ];
      }),
    );
  }

  /**
   * The top-level fields the filters of a search index naming a collaborative text read, by table:
   * a write that changes one writes its row's versions.
   */
  static filters(this: void, { tables }: StoreTables): Map<string, Set<string>> {
    return new Map(
      tables.map((table) => {
        const merge = new Set(table.mergeFields?.map(({ field }) => field));
        return [
          table.name,
          new Set(
            (table.searchIndexes ?? []).flatMap(({ fields: [field, ...filters] }) =>
              field !== undefined && merge.has(field) ? filters.map(root) : [],
            ),
          ),
        ];
      }),
    );
  }

  /** The versions of a field `written` starts, when a search index names it. */
  async of({ table, rowId, field, base }: Written) {
    const starts = base === undefined || base.token === "";
    if (!starts || this.installation.searched.get(table)?.has(field) !== true) return undefined;
    return await this.row(table, rowId, field);
  }

  /** Where the versions of searched text `field` of row `id` of `table` go. */
  async row(table: string, id: string, field: string) {
    this.#handles ??= Promise.all([
      createFunctionHandle(SearchCopy.#VERSION),
      createFunctionHandle(SearchCopy.#RETIRE),
    ]).then(([version, retire]) => ({ version, retire }));
    return { ...(await this.#handles), table, id, field };
  }
}
