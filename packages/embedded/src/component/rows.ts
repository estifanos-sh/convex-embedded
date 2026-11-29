import { v } from "convex/values";

import { Secret } from "./sequenced/secret";
import { Stamp } from "./stamp";
import { query } from "./server";
import type { Sealed } from "../../../../docs/spec/sync/pages.yaml";
import type { Hosted, Refused } from "../../../../docs/spec/sync/reset.md";

export const experimental_reuseContext = true;

const keysValidator = () => v.object({ mac: v.bytes(), key: v.bytes(), caps: v.bytes() });

/** {@link Sealed}: the keys a hosted run seals its cursors under; it reads no stamp ({@link Hosted}). */
export const span = query({
  get args() {
    return {};
  },
  get returns() {
    return keysValidator();
  },
  handler: async (ctx) => {
    const keys = await Secret.span(ctx.db);
    if (keys === undefined) throw Stamp.unsealed();
    return keys;
  },
});

/**
 * {@link Sealed}, {@link Refused}: the keys a device's page read seals its bounds and capabilities
 * under, refused unless the state is current.
 */
export const page = query({
  get args() {
    return {};
  },
  get returns() {
    return keysValidator();
  },
  handler: async (ctx) => {
    await new Stamp(ctx.db).ensure();
    const keys = await Secret.span(ctx.db);
    if (keys === undefined) throw Stamp.unsealed();
    return keys;
  },
});
