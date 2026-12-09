import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

import { options } from "./exporter";
import { Held } from "./held";
import { Paused } from "./paused";
import { Peers } from "./peers";
import { Router } from "./route";
import { Session } from "./session";
import { Titles } from "./titles";

export const client = new ConvexEmbeddedClient(import.meta.env.VITE_CONVEX_URL, options);

export const session = new Session(client);
session.open();

export const held = new Held(client);

export const titles = new Titles(client);

export const router = new Router();

export const peers = new Peers(client);
void peers.open();

export const paused = new Paused(client);
paused.open();

// A hot reload of this module closes the client it replaces, which owns the storage worker.
if (import.meta.hot) import.meta.hot.dispose(() => void client.close());
