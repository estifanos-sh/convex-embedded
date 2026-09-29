import type { GenericMutationCtx } from "convex/server";

import { api } from "../../src/component/_generated/api";
import type { OperationId, ScalarRun } from "../../src/merge/binding";
import type { TextEditor } from "../../src/merge/editor";
import type { DataModel } from "../../src/component/_generated/dataModel";
import { component as componentApi, path, protocol, reference } from "./component";

/** The component functions a mutation no device ran reaches, as its installation names them. */
export const jobComponent = componentApi({
  protocol: {
    writer: protocol("writer"),
    locate: protocol("locate"),
    preview: protocol("preview"),
    edit: protocol("edit"),
    detach: protocol("detach"),
    materialize: protocol("materialize"),
    causalRead: protocol("causalRead"),
    pull: protocol("pull"),
  },
  rows: { changed: reference("components/embedded/rows:changed") },
  rev: { restore: reference("components/embedded/rev:restore") },
});

type Row = { readonly _id: string } & Record<string, unknown>;

/**
 * The context of an application function no device ran, whose component calls land in `ctx`'s
 * transaction: a handler run inside `host.convex.run` commits or rolls back with every call it
 * made, as a Convex mutation and the component calls it makes do.
 */
export class Job {
  /**
   * A splice as an application writes one: it locates the scalars it removes and the one it inserts
   * after, retracts the ones, and anchors the insertion on the other. It answers its last edit.
   */
  static async splice(
    editor: TextEditor,
    index: number,
    remove: number,
    insert: string,
  ): Promise<OperationId<unknown> | null> {
    const scalars: ScalarRun<unknown>[] = [];
    for (let at = index; at < index + remove; at += 1) {
      const located = await editor.locate({ index: at });
      if (located === null) throw new Error(`nothing renders at ${at}`);
      scalars.push({
        operationId: located.id.operationId,
        scalarOffset: located.id.scalarOffset,
        count: 1,
      });
    }
    const retracted = scalars.length > 0 ? await editor.retract({ scalars }) : null;
    if (insert === "") return retracted;
    const before = index === 0 ? null : await editor.locate({ index: index - 1 });
    const written = await editor.insert({
      at: before === null ? { type: "start" } : { type: "after", anchor: before.id },
      text: insert,
    });
    return written.id;
  }

  readonly changed: unknown[] = [];

  constructor(
    private readonly ctx: GenericMutationCtx<DataModel>,
    private readonly rows: readonly Row[],
    private readonly name = "jobs:tally",
    private readonly visibility: "internal" | "public" = "internal",
  ) {}

  get context() {
    const { ctx, rows, name, visibility, changed } = this;
    return {
      auth: { getUserIdentity: async () => null },
      db: {
        get: async (_table: string, id?: string) =>
          rows.find((row) => row._id === (id ?? _table)) ?? null,
        normalizeId: (table: string, id: string) => (id.startsWith(`${table}:`) ? id : null),
      },
      meta: {
        getFunctionMetadata: async () => ({
          name,
          componentPath: "",
          type: "mutation" as const,
          visibility,
        }),
        getRequestMetadata: async () => ({ requestId: "request-1" }),
      },
      runQuery: async (called: unknown, args: never) => {
        const at = path(called) ?? "";
        if (at.endsWith("protocol:writer")) return await ctx.runQuery(api.protocol.writer, args);
        if (at.endsWith("protocol:locate")) return await ctx.runQuery(api.protocol.locate, args);
        if (at.endsWith("protocol:preview")) return await ctx.runQuery(api.protocol.preview, args);
        if (at.endsWith("protocol:materialize"))
          return await ctx.runQuery(api.protocol.materialize, args);
        return [];
      },
      runMutation: async (called: unknown, args: never) => {
        const at = path(called) ?? "";
        if (at.endsWith("rows:changed")) {
          changed.push(args);
          return null;
        }
        if (at.endsWith("protocol:edit")) return await ctx.runMutation(api.protocol.edit, args);
        if (at.endsWith("protocol:detach")) return await ctx.runMutation(api.protocol.detach, args);
        throw new Error(`unexpected ${at}`);
      },
    };
  }
}
