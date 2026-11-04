import type { BaseConvexClientOptions } from "convex/browser";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

import { EmbeddedClient } from "../client/client";
import type { OpenTelemetry } from "../client/otel";
import { Application } from "./application";
import type { ThreadData } from "./host";
import { ThreadRunner } from "./runner";

const DEFAULT_PATH = "embedded.store";

/**
 * Options for the Node and Bun native-storage clients: Convex's client options beside the store's.
 *
 * @remarks The store, its runtime and the application's functions run on a worker thread the
 * client owns. A Convex option the device cannot honour is refused `EMBEDDED_UNSUPPORTED`.
 * @public
 */
export interface ConvexEmbeddedClientOptions extends BaseConvexClientOptions {
  /**
   * The application's generated module, `convex/embedded.generated.ts` as the build emits it: a
   * `file:` URL, or a path resolved from the working directory. The store's worker thread loads
   * the application's schema and functions from it.
   */
  application: URL | string;

  /**
   * The store's file, resolved from the working directory. One client owns it at a time.
   * @defaultValue `"embedded.store"`
   */
  path?: string;

  /** The application's `@opentelemetry/api` module; every diagnostic span is mirrored into it. */
  otel?: OpenTelemetry;
}

/**
 * The client of a host that runs the device in a `worker_threads` Worker (Node, Bun): the
 * application's main thread posts its calls to the thread `entry` runs, as a browser page posts
 * to its worker.
 * @internal
 */
export class ThreadClient extends EmbeddedClient {
  constructor(url: string | undefined, options: ConvexEmbeddedClientOptions, entry: URL) {
    const remote = url === undefined ? undefined : { url };
    const { application, path = DEFAULT_PATH } = options;
    const href = (
      application instanceof URL
        ? application
        : application.startsWith("file:")
          ? new URL(application)
          : pathToFileURL(resolve(application))
    ).href;
    super({
      convex: options,
      hosted: remote,
      otel: options.otel,
      runner: new ThreadRunner({
        application: () => Application.open(href),
        entry,
        path,
        remote,
        start: ({ bundle }) => {
          const data: ThreadData = { application: href, path, bundle };
          return { data };
        },
      }),
    });
  }
}

/**
 * Node client backed by the packaged native storage artifact; `CONVEX_EMBEDDED_NATIVE` names a
 * source-built one instead. Convex's `ConvexReactClient` surface, whose store, runtime and
 * replication run on a worker thread the client starts.
 *
 * @remarks One instance owns its local store until {@link close} resolves. `open()`, or the first
 * call, starts the worker thread; a worker that fails fails the client with `EMBEDDED_RUNTIME`
 * and settles every call it held. See `/platform/node`.
 * @example
 * ```ts
 * const client = new ConvexEmbeddedClient(process.env.CONVEX_URL, {
 *   application: new URL("./convex/embedded.generated.js", import.meta.url),
 * });
 *
 * await client.open();
 * ```
 * @public
 */
export class ConvexEmbeddedClient extends ThreadClient {
  /**
   * Starts nothing: `open()` starts the store's worker thread.
   *
   * @param url The Convex deployment URL, as Convex's clients take it; `undefined` keeps all work
   * on this device.
   * @param options Convex's client options, the application's generated module and the store.
   * @throws {@link EmbeddedError} `EMBEDDED_UNSUPPORTED` for a Convex option the device cannot
   * honour.
   */
  constructor(url: string | undefined, options: ConvexEmbeddedClientOptions) {
    super(url, options, new URL("./node/worker.mjs", import.meta.url));
  }
}
