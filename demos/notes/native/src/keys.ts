import { devices, invite, remove, state, unlock } from "$convex/_embedded/keys";
import { useQuery } from "convex/react";

import { decodeLock, type Keys, type Lock } from "../../lib/devices";

export { devices, invite, remove, state, unlock };

/**
 * The text a locked device shows for one of the account's devices to approve: `keys.state`'s
 * `request` (arch tap-approval §6), `null` while unlocked or on a device whose keys answer none.
 */
export function decodeRequest(keys: Keys | undefined): string | null {
  if (keys === undefined || !("request" in keys)) return null;
  const request: unknown = keys.request;
  return typeof request === "string" ? request : null;
}

/** This device's lock, as the screens that offer a sealed space read it. */
export function useLock(): Lock {
  return decodeLock(useQuery(state, {}));
}
