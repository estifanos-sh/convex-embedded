import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

import { EmbeddedClient, type ConvexOptions } from "../client/client";
import type { OpenTelemetry } from "../client/otel";
import { Application } from "./application";
import type { ThreadData } from "./host";
import { ThreadRunner } from "./runner";
import type { Constructed } from "../../../../docs/spec/runtime/node.yaml";

const DEFAULT_PATH = "embedded.store";

/** {@link Constructed} */
export interface ConvexEmbeddedClientOptions extends ConvexOptions {
  /** {@link Constructed} */
  application: URL | string;

  /** {@link Constructed} */
  path?: string;

  /** {@link Constructed} */
  otel?: OpenTelemetry;
}

/** {@link Constructed} */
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

/** {@link Constructed} */
export class ConvexEmbeddedClient extends ThreadClient {
  /** {@link Constructed} */
  constructor(url: string | undefined, options: ConvexEmbeddedClientOptions) {
    super(url, options, new URL("./node/worker.mjs", import.meta.url));
  }
}
