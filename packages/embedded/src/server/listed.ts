import { queryGeneric, type RegisteredQuery } from "convex/server";
import { v } from "convex/values";

import type { Installation } from "./installation";
import type { Admitted } from "../../../../docs/spec/sync/peers.yaml";

/**
 * {@link Admitted}: whether any principal's directory lists a device key, the one bit a relay
 * built for the deployment subscribes to for each connection it admits. A key is public, so the
 * query takes no secret and answers nothing more: not the principal, index or relay of its row.
 */
export class Listed {
  readonly query: RegisteredQuery<"public", { key: string }, Promise<boolean>>;

  constructor(installation: Installation) {
    this.query = queryGeneric({
      get args() {
        return { key: v.string() };
      },
      get returns() {
        return v.boolean();
      },
      handler: async (ctx, { key }) =>
        await ctx.runQuery(installation.component.directory.listed, { key }),
    });
  }
}
