import { ConvexEmbeddedClient, EmbeddedError } from "@estifanos-sh/convex-embedded/bun";

import { Callback } from "./callback.ts";
import { Home } from "./home.ts";
import { Failures } from "../../../lib/failure.ts";
import { Invites } from "../../../lib/invites.ts";
import { Joins } from "../../../lib/joins.ts";
import { Peers } from "../../../lib/peers.ts";
import { Status } from "../../../lib/stance.ts";
import { FileTokens } from "./tokens.ts";

/**
 * The deployment the notes app syncs with: `NOTES_CONVEX_URL`, or the web demo's
 * `VITE_CONVEX_URL` from the root `.env.local` that `bun run start` loads.
 */
export const deployment = process.env.NOTES_CONVEX_URL ?? process.env.VITE_CONVEX_URL;
/** The web app whose sign-in page runs the passkey ceremony for this terminal. */
export const site = new URL(process.env.NOTES_SITE ?? "https://embedded.trestle.space/");

export const home = new Home(process.env);

export const client = new ConvexEmbeddedClient(deployment, {
  application: new URL("../../../convex/_embedded/contract.ts", import.meta.url),
  path: home.store,
});

export const tokens = new FileTokens(home.session);

export const callback = new Callback(site.href);

export const peers = new Peers(client);

export const standing = new Status(client, peers.state);

export const failures = new Failures(EmbeddedError);

export const joins = new Joins(client, failures);

export const invites = new Invites(client, failures, new URL("/join", site).href);
