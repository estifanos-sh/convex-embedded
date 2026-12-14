import { v } from "convex/values";

import type {
  Approved,
  Invited,
  Leave,
  Unlock,
  Unlocked,
} from "../../../../docs/spec/sync/keys.yaml";
import type { Own } from "../../../../docs/spec/runtime/shim.yaml";
import { Op, type Port } from "./context/port";

/** {@link Own} */
export const KEYS = "_embedded/keys";

const state = v.object({
  kind: v.union(v.literal("locked"), v.literal("unlocked")),
  link: v.union(v.string(), v.null()),
  recovery: v.union(v.string(), v.null()),
  fingerprint: v.string(),
  unverified: v.array(
    v.object({ user: v.string(), kind: v.union(v.literal("unpinned"), v.literal("changed")) }),
  ),
  request: v.union(v.string(), v.null()),
});

const devices = v.array(v.object({ device: v.string(), name: v.string(), current: v.boolean() }));

/** {@link Own} {@link Unlocked} {@link Unlock} {@link Approved} {@link Leave} {@link Invited} */
export class Keys {
  constructor(private readonly port: Port) {}

  /** {@link Own} */
  get module(): Record<string, object> {
    const port = this.port;
    return {
      state: {
        kind: "query",
        visibility: "public",
        placement: "local",
        args: {},
        returns: state,
        handler: () => port.sync(Op.keys, { step: "state" }),
      },
      devices: {
        kind: "query",
        visibility: "public",
        placement: "local",
        args: {},
        returns: devices,
        handler: () => port.sync(Op.keys, { step: "devices" }),
      },
      unlock: {
        kind: "mutation",
        visibility: "public",
        placement: "local",
        args: { value: v.string() },
        returns: v.union(v.null(), v.object({ audience: v.string(), token: v.string() })),
        handler: (_: unknown, { value }: { value: string }) =>
          port.sync(Op.keys, { step: "unlock", value }),
      },
      remove: {
        kind: "mutation",
        visibility: "public",
        placement: "local",
        args: { device: v.string() },
        returns: v.null(),
        handler: (_: unknown, { device }: { device: string }) =>
          port.sync(Op.keys, { step: "remove", device }),
      },
      invite: {
        kind: "mutation",
        visibility: "public",
        placement: "local",
        args: { audience: v.string(), url: v.string() },
        returns: v.object({ token: v.string(), link: v.string() }),
        handler: (_: unknown, { audience, url }: { audience: string; url: string }) =>
          port.sync(Op.keys, { step: "invite", audience, url }),
      },
    };
  }
}
