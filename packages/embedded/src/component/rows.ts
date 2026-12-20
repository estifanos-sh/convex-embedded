import { v } from "convex/values";

import { Secret } from "./sequenced/secret";
import { Stamp } from "./stamp";
import { query } from "./server";
import type { Sealed } from "../../../../docs/spec/sync/pages.yaml";
import type { Hosted, Refused } from "../../../../docs/spec/sync/reset.md";

export const experimental_reuseContext = true;

const keysValidator = () => v.object({ mac: v.bytes(), key: v.bytes(), caps: v.bytes() });

/** {@link Sealed}, {@link Hosted} */
export const span = query({
  get args() {
    return {};
  },
  get returns() {
    return keysValidator();
  },
  handler: async (ctx) => {
    const keys = (await Secret.find(ctx.db))?.span;
    if (keys === undefined) throw Stamp.unsealed();
    return keys;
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
    const keys = (await Secret.find(ctx.db))?.span;
    if (keys === undefined) throw Stamp.unsealed();
    return keys;
  },
});
