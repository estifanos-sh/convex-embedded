import {
  mutationGeneric,
  paginationOptsValidator,
  type RegisteredMutation,
  type TableNamesInDataModel,
} from "convex/server";
import { hostedError } from "../lib/error";
import { ConvexError, v, type Infer } from "convex/values";

import type { ComponentApi } from "../component/_generated/component";
import { currentRuntime } from "../contract/wire";
import type {
  EmbeddedSchema,
  EmbeddedSchemaPlacements,
  MergeField,
  ReplicatedDataModel,
  ServerDataModel,
} from "../schema/define";
import { changedRow } from "./capture";
import { Page } from "./page";
import { Pull } from "./pull";
import { Push } from "./push";
import type { FunctionManifest } from "./query";
import { Remote } from "./remote";
import { runtimeRequestValidator } from "./replay";
import { Replicated } from "./replicated";
import { revisionPageValidator, revisionValidator } from "../contract/revision";

export type EmbeddedComponent = ComponentApi<string | undefined>;
export type MergeFields = ReadonlyMap<string, ReadonlyMap<string, MergeField>>;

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
  contentType: v.string().optional(),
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
export class Embedded<Schema extends EmbeddedSchema = EmbeddedSchema> {
  readonly component: EmbeddedComponent;
  readonly manifest: FunctionManifest | undefined;
  readonly tableNames: string[];
  /** The collaborative fields of each replicated table, by name. */
  readonly mergeFields: MergeFields;
  readonly placements: EmbeddedSchemaPlacements;
  /** Each replicated table's indexes, by name, with the fields each orders by. */
  readonly indexes: ReadonlyMap<string, ReadonlyMap<string, string[]>>;
  readonly replicated: Replicated<ReplicatedDataModel<Schema>>;
  readonly remote = new Remote<ServerDataModel<Schema>>();
  readonly pull: Pull["query"];
  readonly push: Push["mutation"];
  /** The hosted endpoint a replica opens, re-runs and closes the pages it holds through. */
  readonly page: Page["mutation"];
  /**
   * The hosted endpoint that hands a client an upload URL for one local blob. The blob was staged
   * by a replicated mutation the server replays with the same identity as every other push; the
   * wire admits an unauthenticated runtime to push and pull, so it admits one here too.
   * Authorization belongs to the application's mutation.
   */
  readonly upload: RegisteredMutation<
    "public",
    Infer<typeof uploadRequestValidator>,
    Promise<{ uploadUrl: string }>
  > = mutationGeneric({
    args: uploadRequestValidator,
    returns: v.object({ uploadUrl: v.string() }),
    handler: async (ctx, args) => {
      currentRuntime(args.runtime);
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
    this.indexes = new Map(
      schema.store.tables.map((table) => [
        table.name,
        new Map(table.indexes.map((index) => [index.name, index.fields])),
      ]),
    );
    this.mergeFields = new Map(
      Object.entries(schema.mergeFields).map(([table, fields]) => [
        table,
        new Map(fields.map((field) => [field.field, field])),
      ]),
    );
    this.replicated = new Replicated(this);
    this.pull = new Pull(this).query;
    this.push = new Push(this).mutation;
    this.page = new Page(this).mutation;
    this.revisions = this.revisions.bind(this);
  }

  /**
   * The revision functions of one replicated table, ready to export from a module: `create`
   * retains the row as it stands, `get` and `list` read what is retained, `restore` writes a
   * retained revision back over the row, and `remove` deletes one.
   *
   * @example
   * ```ts
   * export const { create, get, list, restore, remove } = embedded.revisions("documents");
   * ```
   */
  revisions<Table extends TableNamesInDataModel<ServerDataModel<Schema>>>(table: Table) {
    const { remote } = this;
    const { rev } = this.component;
    return {
      create: remote.mutation({
        args: { id: v.id(table) },
        returns: revisionValidator,
        handler: async (ctx, args) => {
          const document = await ctx.db.get(args.id);
          if (!document) throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${table} row not found.`);
          const { _id, _creationTime, ...value } = document;
          return await ctx.runMutation(rev.create, {
            table,
            rowId: args.id,
            value,
            deleted: false,
          });
        },
      }),
      get: remote.query({
        args: { id: v.id(table), revId: v.string() },
        returns: v.union(revisionValidator, v.null()),
        handler: async (ctx, args) =>
          await ctx.runQuery(rev.get, { table, rowId: args.id, revId: args.revId }),
      }),
      list: remote.query({
        args: { where: v.object({ id: v.id(table) }), paginationOpts: paginationOptsValidator },
        returns: revisionPageValidator,
        handler: async (ctx, args) =>
          await ctx.runQuery(rev.list, {
            where: { table, rowId: args.where.id },
            paginationOpts: args.paginationOpts,
          }),
      }),
      // A remote handler's row is its plain columns; the collaborative fields are restored by the
      // component, and read back through a replicated query once the restore has settled.
      restore: remote.mutation({
        args: { id: v.id(table), revId: v.string() },
        returns: revisionValidator,
        handler: async (ctx, args) => {
          if (!(await ctx.db.get(args.id)))
            throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${table} row not found.`);
          const revision = await ctx.runMutation(rev.restore, {
            table,
            rowId: args.id,
            revId: args.revId,
          });
          if (revision.deleted)
            throw hostedError(
              "EMBEDDED_INVALID_ARGUMENT",
              "A deleted revision is not restorable here.",
            );
          await ctx.db.replace(args.id, revision.value);
          // A remote mutation's writes reach no fan of their own; the restore moved the row and
          // its fields, so the pages that hold it are dirtied here.
          await ctx.runMutation(this.component.rows.changed, {
            rows: [changedRow(this, table, args.id, { ...revision.value, _id: args.id })],
          });
          return revision;
        },
      }),
      remove: remote.mutation({
        args: { id: v.id(table), revId: v.string(), numItems: v.number() },
        returns: v.object({ deleted: v.number(), isDone: v.boolean() }),
        handler: async (ctx, args) =>
          await ctx.runMutation(rev.remove, {
            table,
            rowId: args.id,
            revId: args.revId,
            numItems: args.numItems,
          }),
      }),
    };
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
