import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

import { Session } from "./session";

export const client = new ConvexEmbeddedClient({ url: import.meta.env.VITE_CONVEX_URL });

export const session = new Session(client);
session.open();

export const clientReady = client.open();
