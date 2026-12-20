import { EmbeddedClient, type ConvexOptions } from "../client/client";
import type { OpenTelemetry } from "../client/otel";
import type { Exported } from "../../../../docs/spec/sync/status.yaml";
import type { Realms } from "../../../../docs/spec/runtime/browser.yaml";
import type { Functions } from "../client/described";
import type { BundleIdentity } from "../worker/identity";
import { WorkerRunner } from "./proxy";
import { Sheet } from "./sheet";
import { handle } from "../client/handle";

/** {@link Realms} */
export interface ConvexEmbeddedClientOptions extends ConvexOptions {
  /** {@link Exported} */
  otel?: OpenTelemetry;
  readonly __convexEmbeddedClientOptionsBrand?: never;
}

/** {@link Realms} */
export class BrowserClient extends EmbeddedClient {
  constructor(
    url: string | undefined,
    options: ConvexEmbeddedClientOptions,
    bundle: BundleIdentity,
    functions: Functions,
  ) {
    const remote =
      url === undefined
        ? undefined
        : { url, authRefreshTokenLeewaySeconds: options.authRefreshTokenLeewaySeconds };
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
