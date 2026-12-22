import { v } from "convex/values";

import type { Analysis } from "../../../../docs/engineering/size.yaml";

/** {@link Analysis}: the validators the deployment's functions built, each a call of one of `v`'s
 * builders, so a crossing that builds its validator again at every call is counted. */
export class Built {
  count = 0;

  constructor() {
    for (const [name, builder] of Object.entries(v)) {
      if (typeof builder !== "function") continue;
      Reflect.set(v, name, (...args: unknown[]): unknown => {
        this.count += 1;
        return Reflect.apply(builder, v, args);
      });
    }
  }
}
