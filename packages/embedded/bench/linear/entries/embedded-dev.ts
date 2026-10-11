import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

import { StoreSubject } from "../store";
import type { Subject } from "../subject";
import storeWorkerUrl from "../worker/store.ts?worker&url";

/** The embedded store through the dev server's module graph, its worker swapped for the probe's. */
export default function subject(storageId: string, name: string): Subject {
  return new StoreSubject(name, storageId, () => new ConvexEmbeddedClient(), {
    marks: "browser-embedded",
    swap: new URL(storeWorkerUrl, import.meta.url),
  });
}
