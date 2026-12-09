import { EmbeddedClient, type ConvexOptions } from "../client/client";
import type { OpenTelemetry } from "../client/otel";
import type { Exported } from "../../../../docs/spec/sync/status.yaml";
import type { Functions } from "../client/described";
import type { BundleIdentity } from "../worker/identity";
import { WorkerRunner } from "./proxy";
import { Sheet } from "./sheet";
import { handle } from "../client/handle";

/**
 * Browser client configuration: Convex's client options.
 *
 * @remarks A Convex option the device cannot honour is not in the type, and one passed anyway is
 * refused `EMBEDDED_UNSUPPORTED`.
 * @public
 */
export interface ConvexEmbeddedClientOptions extends ConvexOptions {
  /** {@link Exported} */
  otel?: OpenTelemetry;
  /** @internal */
  readonly __convexEmbeddedClientOptionsBrand?: never;
}

/**
 * The browser client over the dedicated-worker OPFS runtime: the page realm coordinates lifecycle
 * and exposes the client API while the worker owns durable storage and merge execution. The
 * entry binds the bundle the adapter compiled in.
 */
export class BrowserClient extends EmbeddedClient {
  constructor(
    url: string | undefined,
    options: ConvexEmbeddedClientOptions,
    bundle: BundleIdentity,
    functions: Functions,
  ) {
    const remote = url === undefined ? undefined : { url };
    super({
      convex: options,
      hosted: remote,
      otel: options.otel,
      runner: new WorkerRunner({ bundle, functions, remote }),
    });
    const sheet = new Sheet(this.tracer);
    this[handle].invites.subscribe((link) => {
      if (link !== undefined) void sheet.present(link);
    });
  }
}
