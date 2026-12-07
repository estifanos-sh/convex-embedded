import { useConvexConnectionState } from "convex/react";
import { useSyncExternalStore, type ReactElement } from "react";

import { peers } from "./lib/client";

/**
 * A page's line while the deployment is out of reach and this browser is linked directly to the
 * user's other devices (`Session.state()`'s `links`, docs/spec/sync/peers.yaml, Members): what it
 * writes reaches them now, and everyone else once it is back online. The session counts its
 * member links alone and names nobody, so the line names no co-member of the space and draws no
 * mark: a room's links, and who is behind each, are in no report an application reads.
 */
export function Together(): ReactElement | null {
  const connection = useConvexConnectionState();
  const session = useSyncExternalStore(peers.subscribe, () => peers.state);
  const offline =
    !connection.isWebSocketConnected &&
    (connection.hasEverConnected || connection.connectionRetries > 0);
  const links = session.kind === "open" ? session.links : 0;
  if (!offline || links === 0) return null;
  return (
    <p className="together" role="status">
      No internet. You and{" "}
      {links === 1 ? "your other device are" : `your ${links} other devices are`} editing directly;
      everyone else gets it when you're back online.
    </p>
  );
}
