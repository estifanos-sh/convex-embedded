import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

import { Held } from "./held";
import { Session } from "./session";

export const client = new ConvexEmbeddedClient(import.meta.env.VITE_CONVEX_URL);

export const session = new Session(client);
session.open();

export const held = new Held(client);
