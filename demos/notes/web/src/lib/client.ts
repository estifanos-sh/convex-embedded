import { ConvexEmbeddedClient, EmbeddedError } from "@estifanos-sh/convex-embedded/browser";

import { Failures } from "../../../lib/failure";
import { Peers } from "../../../lib/peers";
import { Status } from "../../../lib/stance";

import { options } from "./exporter";
import { Held } from "./held";
import { Router } from "./route";
import { Titles } from "./titles";

export const client = new ConvexEmbeddedClient(import.meta.env.VITE_CONVEX_URL, options);

export const failures = new Failures(EmbeddedError);

export const held = new Held(client);

export const titles = new Titles(client);

export const router = new Router();

export const peers = new Peers(client);
void peers.open();

export const standing = new Status(client, peers.state);

// A hot reload of this module closes the client it replaces, which owns the storage worker.
if (import.meta.hot) import.meta.hot.dispose(() => void client.close());
