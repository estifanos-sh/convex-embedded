import { ThreadClient, type ConvexEmbeddedClientOptions } from "./base";
import type { Constructed } from "../../../../docs/spec/runtime/node.yaml";

export { ThreadClient, type ConvexEmbeddedClientOptions };

/** {@link Constructed} */
export class ConvexEmbeddedClient extends ThreadClient {
  /** {@link Constructed} */
  constructor(url: string | undefined, options: ConvexEmbeddedClientOptions) {
    super(url, options, new URL("./node/worker.mjs", import.meta.url));
  }
}
