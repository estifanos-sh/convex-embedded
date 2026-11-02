import {
  createFunctionHandle,
  makeFunctionReference,
  mutationGeneric,
  queryGeneric,
} from "convex/server";
import { v } from "convex/values";

import { components } from "../../../../../demos/notes/convex/_generated/api";
import type { Declared } from "../../../../../docs/spec/sync/reset.md";
import type { Rest } from "../../../../../docs/spec/search/versions.yaml";

// The component's sequencer as the product checks read it: a field's counts and floor, the tables
// still holding its documents, what a page discloses of it, and a replica's pins released. The functions use the generic builders, as the
// bench app deploys without codegen.

/**
 * Release every pin of a replica, as a reclaim of its writer does: `drain-text` releases its
 * returning device's, so the field collects the base its offline records stand on.
 */
export const unpin = mutationGeneric({
  args: { replicaId: v.string() },
  handler: (ctx, args) => ctx.runMutation(components.embedded.sequencer.unpin, args),
});

export const stats = queryGeneric({
  args: { field: v.string() },
  handler: (ctx, args) => ctx.runQuery(components.embedded.sequencer.stats, args),
});

/** The tables still holding a document of the field: none once a deleted row's is collected. */
export const kept = queryGeneric({
  args: { field: v.string() },
  handler: (ctx, args) => ctx.runQuery(components.embedded.sequencer.kept, args),
});

/** Each row's lineage id, which names its fields: a device's insert keeps the id it minted. */
export const lineages = queryGeneric({
  args: { rows: v.array(v.object({ table: v.string(), id: v.string() })) },
  handler: (ctx, args) => ctx.runQuery(components.embedded.sequencer.lineages, args),
});

/** What a page that read the field discloses of it: the bench's devices are signed out. */
export const disclose = queryGeneric({
  args: { field: v.string() },
  handler: (ctx, args) => ctx.runQuery(components.embedded.sequencer.disclose, args),
});

/**
 * The search versions of titles `ids` ({@link Rest}), each with the row
 * as the deployment holds it: the versions' texts and filters, the versions the field's marks
 * name, and the settlements it still owes.
 */
export const versions = queryGeneric({
  args: { ids: v.array(v.string()) },
  handler: async (ctx, { ids }) => {
    const wanted = new Set(ids);
    const held = (await ctx.db.query("embeddedSearch_titles").collect()).filter((version) =>
      wanted.has(String(version.row)),
    );
    return await Promise.all(
      ids.map(async (id) => {
        const row = ctx.db.normalizeId("titles", id);
        const stored = row === null ? null : await ctx.db.get(row);
        const marks = await ctx.runQuery(components.embedded.sequencer.searched, {
          table: "titles",
          rowId: id,
          field: "title",
        });
        return {
          id,
          live: stored !== null,
          run: stored === null ? null : stored.run,
          versions: held
            .filter((version) => String(version.row) === id)
            .map((version) => ({
              id: String(version._id),
              title: version.title,
              run: version.run,
            })),
          marked: marks.versions,
          duties: marks.duties,
        };
      }),
    );
  },
});

// Convex keeps this module's evaluated context for the next call it serves, so a warm call
// evaluates no module (the embedded server and its engine); the module keeps no state.
export const experimental_reuseContext = true;

/** Writes nothing: a call the `reset` check waits to see in the function log, after every slice's. */
export const mark = mutationGeneric({
  args: {},
  handler: () => null,
});

/** The search handles this deployment's calls hand the component (the `handles` check). */
export const handles = queryGeneric({
  args: {},
  handler: async () => ({
    version: await createFunctionHandle(makeFunctionReference<"mutation">("embedded:version")),
    retire: await createFunctionHandle(makeFunctionReference<"mutation">("embedded:retire")),
  }),
});

/**
 * A push's `begin` with no pins, a device call that queues nothing, handing the component
 * `handles`: the `handles` check's stale ones, or this deployment's.
 */
export const begin = mutationGeneric({
  args: {
    handles: v.object({
      version: v.function({ fnType: "mutation" }),
      retire: v.function({ fnType: "mutation" }),
    }),
  },
  handler: async (ctx, { handles }) => {
    const writer = new Uint8Array(17).fill(0x5a);
    writer[0] = 0x01;
    const epoch = await ctx.runQuery(components.embedded.contracts.epoch, {});
    await ctx.runMutation(components.embedded.sequencer.begin, {
      writer: writer.buffer,
      pins: [],
      handles,
      epoch: epoch?.id ?? null,
    });
    return null;
  },
});

/** Where the component's state stands against the deployment's wire contract. */
export const standing = queryGeneric({
  args: {},
  handler: (ctx) => ctx.runQuery(components.embedded.contracts.read, {}),
});

/**
 * Begin the reset with `declared` as a release's schema would declare them ({@link Declared}), and
 * this app's search handles: the `reset` check's release that drops a field and changes a kind.
 * Answers the standing the call found.
 */
export const reset = mutationGeneric({
  args: {
    declared: v.array(
      v.object({ table: v.string(), field: v.string(), kind: v.any(), searched: v.boolean() }),
    ),
  },
  handler: async (ctx, { declared }) => {
    const [version, retire] = await Promise.all([
      createFunctionHandle(makeFunctionReference<"mutation">("embedded:version")),
      createFunctionHandle(makeFunctionReference<"mutation">("embedded:retire")),
    ]);
    const found = await ctx.runQuery(components.embedded.contracts.read, {});
    await ctx.runMutation(components.embedded.contracts.reset, {
      handles: { version, retire },
      declared,
    });
    return found;
  },
});
