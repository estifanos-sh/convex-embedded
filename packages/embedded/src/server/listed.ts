import { queryGeneric, type RegisteredQuery } from "convex/server";
import { v } from "convex/values";

import type { Installation } from "./installation";
import type { Admitted } from "../../../../docs/spec/sync/peers.yaml";

/** {@link Admitted} */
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
