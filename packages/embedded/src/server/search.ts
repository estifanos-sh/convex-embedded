import {
  createFunctionHandle,
  type GenericDocument,
  makeFunctionReference,
  type PaginationResult,
} from "convex/server";
import type { Value as ConvexValue } from "convex/values";

import type { StoreTables } from "../schema/define";
import { root } from "../schema/disclosure";
import type { Handles } from "../component/sequenced/handles";
import type { Installation } from "./installation";
import type { Written } from "./writes";
import type { Kept } from "../../../../docs/spec/search/handles.yaml";
import type { Versioned } from "../../../../docs/spec/search/hosted.yaml";
import type { Versions as VersionsRule } from "../../../../docs/spec/search/versions.yaml";

/**
 * Where a searched collaborative text's versions go ({@link VersionsRule}): the
 * internal functions `convex/embedded.ts` exports (`Versions`), and the row and field they write.
 * The component writes a version through `version` in each placement that moves the text, and
 * deletes them through `retire`, by handles each app call that may reach them hands it
 * ({@link Kept}): a field's head keeps only its row and field.
 */
export class SearchCopy {
  static readonly #VERSION = makeFunctionReference<"mutation">("embedded:version");
  static readonly #RETIRE = makeFunctionReference<"mutation">("embedded:retire");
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
  >("embedded:hits");

  #handles: Promise<Handles> | undefined;

  constructor(private readonly installation: Installation) {}

  /** The application table holding the versions of `table`'s searched texts. */
  static table(this: void, table: string): string {
    return `embeddedSearch_${table}`;
  }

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
   * search through one reads the text's versions ({@link Versioned}).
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
  of({ table, rowId, field, base }: Written) {
    const starts = base === undefined || base.token === "";
    if (!starts || this.installation.searched.get(table)?.has(field) !== true) return undefined;
    return { table, id: rowId, field };
  }

  /**
   * The handles a component call that may write or delete versions takes, as its `handles`
   * argument: none where the schema searches no collaborative text, whose app then exports no
   * `version` or `retire` the bundler requires. Made once a module context, in this deployment; a
   * making that failed is made again by the next call.
   */
  async handed(): Promise<{ handles?: Handles }> {
    if (![...this.installation.searched.values()].some((fields) => fields.size > 0)) return {};
    const made = (this.#handles ??= Promise.all([
      createFunctionHandle(SearchCopy.#VERSION),
      createFunctionHandle(SearchCopy.#RETIRE),
    ]).then(([version, retire]) => ({ version, retire })));
    try {
      return { handles: await made };
    } catch (error) {
      if (this.#handles === made) this.#handles = undefined;
      throw error;
    }
  }
}
