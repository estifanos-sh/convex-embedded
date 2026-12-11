/** {@link SurfaceLaw} */
import type { ConvexClient } from "convex/browser";
import type { EmbeddedClient } from "./client";
import type { Surface as SurfaceLaw } from "../../../../docs/spec/runtime/client.yaml";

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
