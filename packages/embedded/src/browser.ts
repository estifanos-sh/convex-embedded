import {
  embeddedFunctions,
  embeddedIdentity,
  embeddedShell,
} from "virtual:convex-embedded/identity";
import { BundleIdentity } from "./worker/identity";
import { Functions } from "./client/described";
import { EmbeddedDefinitionError } from "./lib/error";
import { BrowserClient, type ConvexEmbeddedClientOptions } from "./browser/client";
import { Shell } from "./browser/shell";
import { handle } from "./client/handle";
import type { Browser } from "../../../docs/spec/runtime/entries.yaml";
import type { Opened, Surface } from "../../../docs/spec/runtime/client.yaml";

// docs/engineering/shape.yaml, Root
/** {@link Browser} {@link Surface} */
export class ConvexEmbeddedClient extends BrowserClient {
  /** {@link Browser} {@link Opened} */
  constructor(url?: string, options: ConvexEmbeddedClientOptions = {}) {
    const bundle = BundleIdentity.decode(embeddedIdentity);
    const functions = Functions.decode(embeddedFunctions);
    if (bundle === undefined || functions === undefined) {
      throw new EmbeddedDefinitionError(
        "ConvexEmbeddedClient received a malformed bundle identity.",
      );
    }
    super(url, options, bundle, functions);
    const shell = new Shell(embeddedShell);
    // docs/spec/runtime/entries.yaml, Installed
    const stop = this[handle].connection.subscribe(({ local }) => {
      if (local.status === "idle" || local.status === "unopened") return;
      stop();
      shell.install();
    });
  }
}

export * from "./public";
export type { ConvexEmbeddedClientOptions } from "./browser/client";
