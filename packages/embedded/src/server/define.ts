import {
  mutationGeneric,
  type RegisteredMutation,
  type TableNamesInDataModel,
} from "convex/server";
import { ConvexError, v, type Infer } from "convex/values";

import type { ComponentApi } from "../component/_generated/component";
import { currentRuntime } from "../contract/wire";
import type {
  EmbeddedSchema,
  EmbeddedSchemaPlacements,
  ReplicatedDataModel,
  ServerDataModel,
} from "../schema/define";
import type { EmbeddedMergeKind } from "../schema/meta";
import { compileStorageIdPaths, type CompiledStorageIdPaths } from "../storage/id";
import { Pull } from "./pull";
import { Push } from "./push";
import type { FunctionManifest } from "./query";
import { Remote } from "./remote";
import { runtimeRequestValidator } from "./replay";
import { Replicated } from "./replicated";
import { Revisions } from "./revisions";

export type EmbeddedComponent = ComponentApi<string | undefined>;
export type MergeFields = Map<string, Map<string, EmbeddedMergeKind>>;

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

/**
 * Application bindings required to expose an embedded Convex surface.
 *
 * @typeParam Schema The placement-aware schema used by the app.
 * @remarks
 * `manifest` restricts device execution to functions discovered by the bundler.
 */
export type DefineEmbeddedOptions<Schema extends EmbeddedSchema> = {
  component: EmbeddedComponent;
  manifest?: FunctionManifest;
  schema: Schema;
};

const uploadRequestValidator = v.object({
  localStorageId: v.string(),
  sha256: v.string(),
  size: v.number(),
  contentType: v.optional(v.string()),
  runtime: runtimeRequestValidator,
});

/**
 * The server builders and transport functions of one embedded application: `replicated` for
 * functions that can execute on a device, `remote` for hosted-only ones, `revisions` for a
 * table's retained rows, and the `pull`, `push`, and `upload` endpoints a client replicates
 * through.
 *
 * @typeParam Schema The schema supplied to {@link defineEmbedded}.
 */
export class Embedded<Schema extends EmbeddedSchema = EmbeddedSchema> implements Installation {
  readonly component: EmbeddedComponent;
  readonly manifest: FunctionManifest | undefined;
  readonly tableNames: string[];
  readonly mergeFields: MergeFields = new Map();
  readonly requiredMergeFields: MergeFields = new Map();
  readonly placements: EmbeddedSchemaPlacements;
  readonly storageIdPaths: Map<string, CompiledStorageIdPaths>;
  readonly replicated: Replicated<ReplicatedDataModel<Schema>>;
  readonly remote = new Remote<ServerDataModel<Schema>>();
  readonly pull: Pull["query"];
  readonly push: Push["mutation"];
  /** The hosted endpoint that hands an authenticated client an upload URL for one local blob. */
  readonly upload: RegisteredMutation<
    "public",
    Infer<typeof uploadRequestValidator>,
    Promise<{ uploadUrl: string }>
  > = mutationGeneric({
    args: uploadRequestValidator,
    returns: v.object({ uploadUrl: v.string() }),
    handler: async (ctx, args) => {
      currentRuntime(args.runtime);
      if ((await ctx.auth.getUserIdentity()) === null) throw new ConvexError("UNAUTHENTICATED");
      const invalid =
        args.localStorageId.length === 0
          ? "localStorageId must not be empty"
          : !/^[0-9a-f]{64}$/.test(args.sha256)
            ? "sha256 must be a lowercase 64-character hex digest"
            : !Number.isSafeInteger(args.size) || args.size < 0
              ? "size must be a nonnegative safe integer"
              : undefined;
      if (invalid !== undefined) {
        throw new ConvexError({
          code: "EMBEDDED_UPLOAD_INVALID",
          message: `Embedded upload ${invalid}.`,
        });
      }
      return { uploadUrl: await ctx.storage.generateUploadUrl() };
    },
  });

  constructor({ component, manifest, schema }: DefineEmbeddedOptions<Schema>) {
    this.component = component;
    this.manifest = manifest;
    this.placements = schema.placements;
    this.tableNames = schema.placements.replicatedTables;
    for (const [table, fields] of Object.entries(schema.mergeFields)) {
      this.mergeFields.set(table, new Map(fields.map((field) => [field.field, field.kind])));
      const required = fields.filter((field) => field.optional !== true);
      if (required.length > 0) {
        this.requiredMergeFields.set(
          table,
          new Map(required.map((field) => [field.field, field.kind])),
        );
      }
    }
    this.storageIdPaths = new Map(
      Object.entries(schema.analysis.storageIdPaths).map(([table, paths]) => [
        table,
        compileStorageIdPaths(paths),
      ]),
    );
    this.replicated = new Replicated(this);
    this.pull = new Pull(this).query;
    this.push = new Push(this).mutation;
    this.revisions = this.revisions.bind(this);
  }

  /**
   * The revision functions of one replicated table, ready to export from a module.
   *
   * @example
   * ```ts
   * export const { create, get, list, restore, remove } = embedded.revisions("documents");
   * ```
   */
  revisions<Table extends TableNamesInDataModel<ServerDataModel<Schema>>>(
    table: Table,
  ): Revisions<ServerDataModel<Schema>, Table> {
    return new Revisions(this.remote, this.component, table);
  }
}

/**
 * Creates the replicated, remote, and synchronization functions for an embedded app.
 *
 * @typeParam Schema The placement-aware application schema.
 * @param options Component, schema, and optional function manifest bindings.
 * @returns Builders for application functions plus the pull, push, and upload endpoints.
 * @example
 * ```ts
 * const embedded = defineEmbedded({ component, schema, manifest });
 * export const { pull, push, replicated, remote } = embedded;
 * ```
 */
export function defineEmbedded<Schema extends EmbeddedSchema>(
  options: DefineEmbeddedOptions<Schema>,
): Embedded<Schema> {
  return new Embedded(options);
}
