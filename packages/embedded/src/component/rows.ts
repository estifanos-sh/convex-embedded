import { v } from "convex/values";

import { Secret } from "./sequenced/secret";
import { Stamp } from "./stamp";
import { query } from "./server";
import type { Sealed } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Sealed}: the keys a page read seals its span's bounds under. */
export const span = query({
  args: {},
  returns: v.object({ mac: v.bytes(), key: v.bytes() }),
  handler: async (ctx) => {
    const keys = await Secret.span(ctx.db);
    if (keys === undefined) throw Stamp.unsealed();
    return keys;
  },
});
