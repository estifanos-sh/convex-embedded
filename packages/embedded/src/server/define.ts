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
} from "../schema/define";
import { Editor } from "../merge/editor";
import { Recovery } from "../merge/recovery";
import { Page } from "./page";
import { Pull } from "./pull";
import { Push } from "./push";
import type { FunctionManifest } from "./query";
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
 * functions that can execute on a device, `revisions` for a table's retained rows, and the `pull`, `push`, and `upload` endpoints a client replicates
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
  /** The collaborative texts of each table that a search index searches, mirrored in the row. */
  readonly mirrored: ReadonlyMap<string, ReadonlySet<string>>;
  readonly replicated: Replicated<ReplicatedDataModel<Schema>>;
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
    this.mirrored = new Map(
      schema.store.tables.map((table) => [
        table.name,
        new Set(
          (table.searchIndexes ?? []).flatMap(({ fields: [field] }) =>
            field !== undefined && this.mergeFields.get(table.name)?.get(field)?.kind === "text"
              ? [field]
              : [],
          ),
        ),
      ]),
    );
    this.replicated = new Replicated(this);
    this.pull = new Pull(this).query;
    this.push = new Push(this).mutation;
    this.page = new Page(this).mutation;
    // The transport endpoints run on the deployment but are no application function: the bundler
    // leaves them out of the manifest, so the module exporting them stays importable by device
    // code beside the replicated builders.
    for (const endpoint of [this.pull, this.push, this.page, this.upload])
      Object.assign(endpoint, { __embeddedPlacement: "transport" });
    this.revisions = this.revisions.bind(this);
  }

  /**
   * The revision functions of one replicated table, ready to export from a module: `create`
   * retains the row as it stands, `get` and `list` read what is retained, `restore` writes a
   * retained revision back over the row, and `remove` deletes one. Each is replicated: a device
   * reads and restores its own revisions offline, among them the version of every write the
   * deployment refused, and the deployment replays each restore as an ordinary mutation.
   *
   * @example
   * ```ts
   * export const { create, get, list, restore, remove } = embedded.revisions("documents");
   * ```
   */
  revisions<Table extends TableNamesInDataModel<ReplicatedDataModel<Schema>>>(table: Table) {
    const { query, mutation } = this.replicated;
    const { rev } = this.component;
    // A revision names its row by the table's id, so a device's result and the deployment's
    // replay of it name one row.
    const revision = v.object({ ...revisionValidator.fields, rowId: v.id(table) });
    const page = v.object({ ...revisionPageValidator.fields, page: v.array(revision) });
    const merged = this.mergeFields.get(table);
    return {
      create: mutation({
        args: { id: v.id(table) },
        returns: revision,
        handler: async (ctx, args) => {
          const document = await ctx.db.get(args.id);
          if (!document) throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${table} row not found.`);
          // A savepoint's value is the row's plain fields; its collaborative ones are snapshots.
          const value = Object.fromEntries(
            Object.entries(document).filter(([key]) => !key.startsWith("_") && !merged?.has(key)),
          );
          const created = await ctx.runMutation(rev.create, {
            table,
            rowId: args.id,
            value,
            deleted: false,
          });
          return { ...created, rowId: args.id };
        },
      }),
      get: query({
        args: { id: v.id(table), revId: v.string() },
        returns: v.union(revision, v.null()),
        handler: async (ctx, args) => {
          const held = await ctx.runQuery(rev.get, { table, rowId: args.id, revId: args.revId });
          return held === null ? null : { ...held, rowId: args.id };
        },
      }),
      list: query({
        args: { where: v.object({ id: v.id(table) }), paginationOpts: paginationOptsValidator },
        returns: page,
        handler: async (ctx, args) => {
          const listed = await ctx.runQuery(rev.list, {
            where: { table, rowId: args.where.id },
            paginationOpts: args.paginationOpts,
          });
          return {
            ...listed,
            page: listed.page.map((held) => ({ ...held, rowId: args.where.id })),
          };
        },
      }),
      restore: mutation({
        args: { id: v.id(table), revId: v.string() },
        returns: revision,
        handler: async (ctx, args) => {
          const current = await ctx.db.get(args.id);
          if (!current) throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${table} row not found.`);
          const at = { table, rowId: args.id, revId: args.revId };
          // The restore is taken first: a device's replay carries a revision the deployment may
          // never have held, and the restore is what answers it.
          const revision = await ctx.runMutation(rev.restore, at);
          if (revision.origin === "conflict" || revision.origin === "rejected") {
            // A refused write is written again as a new one: its plain value through the row, its
            // groups' edits through each field's editor, judged on the field as it stands now.
            // A row with collaborative fields is written by patch: the fields the value leaves
            // out are cleared, and the collaborative ones are the groups' to write.
            if (revision.deleted) {
              await ctx.db.delete(args.id);
              return { ...revision, rowId: args.id };
            }
            if (revision.value !== undefined)
              await ctx.db.patch(args.id, {
                ...Object.fromEntries(
                  Object.keys(current)
                    .filter((key) => !key.startsWith("_") && !merged?.has(key))
                    .map((key) => [key, undefined]),
                ),
                ...revision.value,
              });
            for (const group of await ctx.runQuery(rev.restoreRead, at)) {
              const editor = ctx.db.field(table, args.id, group.field);
              if (!(editor instanceof Editor))
                throw hostedError(
                  "EMBEDDED_INVARIANT",
                  "A field's editor is not the merge editor.",
                );
              await new Recovery(editor).author(group.bytes);
            }
            return { ...revision, rowId: args.id };
          }
          if (revision.deleted)
            throw hostedError(
              "EMBEDDED_INVALID_ARGUMENT",
              "A deleted revision is not restorable here.",
            );
          await ctx.db.replace(args.id, revision.value);
          return { ...revision, rowId: args.id };
        },
      }),
      remove: mutation({
        args: { id: v.id(table), revId: v.string() },
        returns: v.null(),
        handler: async (ctx, args) =>
          await ctx.runMutation(rev.remove, { table, rowId: args.id, revId: args.revId }),
      }),
    };
  }
}

/**
 * Creates the replicated and synchronization functions for an embedded app. A plain Convex
 * function is hosted.
 *
 * @typeParam Schema The placement-aware application schema.
 * @param options Component, schema, and optional function manifest bindings.
 * @returns Builders for application functions plus the pull, push, and upload endpoints.
 * @example
 * ```ts
 * const embedded = defineEmbedded({ component, schema, manifest });
 * export const { pull, push, replicated } = embedded;
 * ```
 */
export function defineEmbedded<Schema extends EmbeddedSchema>(
  options: DefineEmbeddedOptions<Schema>,
): Embedded<Schema> {
  return new Embedded(options);
}
