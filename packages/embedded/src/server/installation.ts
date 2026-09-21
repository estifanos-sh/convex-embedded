import type { ComponentApi } from "../component/_generated/component";
import type { EmbeddedSchema, EmbeddedSchemaPlacements } from "../schema/define";
import { compileStorageIdPaths, type CompiledStorageIdPaths } from "../storage/id";
import { schemaMergeFields, type FunctionManifest } from "./query";

export type EmbeddedComponent = ComponentApi<string | undefined>;
export type MergeKind = "text" | "count" | "doc" | "set";
export type MergeFields = Map<string, Map<string, MergeKind>>;

/** What one application installed its embedded functions with, derived once from its schema. */
export interface Installation {
  readonly component: EmbeddedComponent;
  readonly manifest: FunctionManifest | undefined;
  readonly tableNames: string[];
  readonly mergeFields: MergeFields;
  readonly requiredMergeFields: MergeFields;
  readonly placements: EmbeddedSchemaPlacements;
  readonly storageIdPaths: Map<string, CompiledStorageIdPaths>;
}

export function installation(
  component: EmbeddedComponent,
  schema: EmbeddedSchema,
  manifest: FunctionManifest | undefined,
): Installation {
  const { placements } = schema;
  return {
    component,
    manifest,
    tableNames: placements.replicatedTables,
    mergeFields: schemaMergeFields(schema),
    requiredMergeFields: schemaMergeFields(schema, true),
    placements,
    storageIdPaths: new Map(
      Object.entries(schema.analysis.storageIdPaths).map(([table, paths]) => [
        table,
        compileStorageIdPaths(paths),
      ]),
    ),
  };
}
