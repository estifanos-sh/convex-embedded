import {
  ConvexEmbeddedClient,
  EmbeddedError,
  UploadFetch,
} from "@estifanos-sh/convex-embedded/browser";

import { Clock } from "../../../lib/clock";
import { Failures } from "../../../lib/failure";
import { Invites } from "../../../lib/invites";
import { Joins } from "../../../lib/joins";
import { Peers } from "../../../lib/peers";
import { Status } from "../../../lib/stance";

import { options } from "./exporter";
import { Router } from "./route";
import { Titles } from "./titles";
import { Viewport } from "./viewport";

export const client = new ConvexEmbeddedClient(import.meta.env.VITE_CONVEX_URL, options);

/** Fulfills the device-local upload URLs `generateUploadUrl` answers (runtime/client.yaml, Uploaded). */
export const upload = new UploadFetch(client).fetch;

export const failures = new Failures(EmbeddedError);

export const titles = new Titles(client);

export const joins = new Joins(client, failures);

export const invites = new Invites(client, failures, `${location.origin}/join`);

export const router = new Router();

export const viewport = new Viewport();

export const peers = new Peers(client);
void peers.open();

export const standing = new Status(client, peers.state);

export const clock = new Clock();
clock.open();

// A hot reload of this module closes the client it replaces, which owns the storage worker.
if (import.meta.hot)
  import.meta.hot.dispose(() => {
    clock.close();
    void client.close();
  });
