import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

export const client = new ConvexEmbeddedClient({ url: import.meta.env.VITE_CONVEX_URL });

export const clientReady = client.open();
