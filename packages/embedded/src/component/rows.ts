import { v } from "convex/values";

import { Secret } from "./sequenced/secret";
import { Stamp } from "./stamp";
import { query } from "./server";
import type { Sealed } from "../../../../docs/spec/sync/pages.yaml";
import type { Hosted, Refused } from "../../../../docs/spec/sync/reset.md";

export const experimental_reuseContext = true;

const keysValidator = () => v.object({ caps: v.bytes() });

/** {@link Sealed}, {@link Hosted} */
export const span = query({
  get args() {
    return {};
  },
  get returns() {
    return keysValidator();
  },
  handler: async (ctx) => {
    const caps = (await Secret.find(ctx.db))?.caps;
    if (caps === undefined) throw Stamp.unsealed();
    return { caps: caps.slice().buffer };
  },
});

/** {@link Sealed}, {@link Refused} */
export const page = query({
  get args() {
    return {};
  },
  get returns() {
    return keysValidator();
  },
  handler: async (ctx) => {
    await new Stamp(ctx.db).ensure();
    const caps = (await Secret.find(ctx.db))?.caps;
    if (caps === undefined) throw Stamp.unsealed();
    return { caps: caps.slice().buffer };
  },
});
