/**
 * Type-level check, compiled by `vp check` and never run: every public member of Convex's
 * `ConvexClient` (`convex/browser`) that a device's client carries has the same type on both,
 * so code written against `ConvexClient` runs on the Embedded client unchanged. Not carried:
 * `client`, Convex's sync engine; `closed`, which `ConvexReactClient` holds private and the client
 * is assignable to that; `disabled`, an option the device refuses; `onPaginatedUpdate_experimental`,
 * unbuilt.
 */
import type { ConvexClient } from "convex/browser";
import type { EmbeddedClient } from "./client";

type Surface =
  | "action"
  | "close"
  | "connectionState"
  | "getAuth"
  | "mutation"
  | "onUpdate"
  | "query"
  | "setAuth"
  | "subscribeToConnectionState";

declare const embedded: EmbeddedClient;
declare const convex: ConvexClient;

export const asConvex: Pick<ConvexClient, Surface> = embedded;
export const asEmbedded: Pick<EmbeddedClient, Surface> = convex;
