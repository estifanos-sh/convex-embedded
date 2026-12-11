import { ThreadClient, type ConvexEmbeddedClientOptions } from "../node/client";
import type { Opened } from "../../../../docs/spec/runtime/client.yaml";
import type { Socket } from "../../../../docs/spec/errors/unsupported.yaml";
import type { Threaded } from "../../../../docs/spec/runtime/bun.yaml";
import type { Worker as WorkerLaw } from "../../../../docs/spec/runtime/thread.yaml";

export type { ConvexEmbeddedClientOptions };

/** {@link Threaded} {@link WorkerLaw} */
export class ConvexEmbeddedClient extends ThreadClient {
  /** {@link Opened} {@link Socket} */
  constructor(url: string | undefined, options: ConvexEmbeddedClientOptions) {
    super(url, options, new URL("./bun/worker.mjs", import.meta.url));
  }
}
