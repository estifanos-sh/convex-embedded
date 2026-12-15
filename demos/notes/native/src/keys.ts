import { devices, invite, remove, state, unlock } from "$convex/_embedded/keys";
import { useQuery } from "convex/react";

import { decodeLock, decodeRequest, type Lock } from "../../lib/devices";

export { decodeRequest, devices, invite, remove, state, unlock };

/** This device's lock, as the screens that offer a sealed space read it. */
export function useLock(): Lock {
  return decodeLock(useQuery(state, {}));
}
