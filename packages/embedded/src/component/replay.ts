import { v } from "convex/values";

import { Commit } from "./commit";
import { Ledger } from "./ledger";
import { Copies } from "./copies";
import { Writer } from "./merge/writer";
import {
  commitRequestValidator,
  mirroredValidator,
  prepareRequestValidator,
  preparedValidator,
  settlementValidator,
} from "./model";
import { mutation, query } from "./server";

// A replay's two calls into the component live apart from the rest of the protocol, so each
// evaluates only the modules it runs.

export const commit = mutation({
  args: { request: commitRequestValidator },
  returns: v.object({ settlement: settlementValidator, mirror: v.array(mirroredValidator) }),
  handler: (ctx, args) => new Commit(ctx).apply(args.request),
});

/**
 * What a replay reads of the component before its handler runs, in one call: the ledger's record
 * of it and of the replay it was sent behind, and the cut each carried group's context names.
 */
export const prepare = query({
  args: prepareRequestValidator.fields,
  returns: preparedValidator,
  handler: async (ctx, { identity, mutationId, replayId, after, cuts, rows }) => {
    const ledger = new Ledger(ctx);
    const writer = new Writer(ctx);
    const [replayed, logical, behind, read, held] = await Promise.all([
      ledger.replay(identity, replayId),
      ledger.logical(identity, mutationId),
      after === undefined ? null : ledger.logical(identity, after).then((found) => found === null),
      Promise.all(cuts.map(({ update, shape, ...at }) => writer.prepared(at, update, shape))),
      new Copies(ctx).read(rows),
    ]);
    return {
      settled: replayed !== null || logical !== null,
      behind: behind === true,
      cuts: read,
      rows: held,
    };
  },
});

// Convex keeps this module's evaluated context for the next call it serves (convex-backend
// `AnalyzedModule::reuse_context`), so a call evaluates no module; the component keeps no module
// state, so nothing leaks between calls.
export const experimental_reuseContext = true;
