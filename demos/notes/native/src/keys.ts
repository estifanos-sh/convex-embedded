import { devices, invite, remove, state, unlock } from "$convex/_embedded/keys";

import type { Keys } from "../../lib/devices";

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
