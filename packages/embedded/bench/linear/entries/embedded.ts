import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

import { StoreSubject } from "../store";
import type { Subject } from "../subject";

/** The embedded store's production build: its worker is the probe's, which the build put there. */
export default function subject(storageId: string, name: string): Subject {
  return new StoreSubject(name, storageId, () => new ConvexEmbeddedClient(), {
    marks: "/assets/store-",
  });
}
