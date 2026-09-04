/**
 * Shared terminal-signal detection and rotation-churn bounding for both the native client remote
 * loop and the browser worker runtime. One definition of each signal the loop must stop on, and of
 * the rotation breaker, so the two remotes cannot drift.
 *
 * @internal
 */
import { errorMessage } from "../lib/error";

/** Prefix of the native remote's terminal client-retirement error message (Rust `RemoteError::Retired`). */
export const REMOTE_CLIENT_RETIRED_PREFIX = "remote client retired:";

/** Prefix of the native remote's deployment-mismatch error (Rust `RemoteError::DeploymentMismatch`). */
const REMOTE_DEPLOYMENT_MISMATCH_PREFIX = "remote deployment mismatch:";

/**
 * A wire contract the deployment will not speak. Nothing about the client changes between turns, so
 * every retry fails identically; a host that keeps retrying never recovers and never reports.
 */
export function isRemoteDeploymentMismatch(error: unknown): boolean {
  return errorMessage(error).startsWith(REMOTE_DEPLOYMENT_MISMATCH_PREFIX);
}

/**
 * Trips once more than three rotations are attempted inside a five-minute window, so a client the
 * server keeps retiring surfaces the terminal signal instead of rotating forever.
 */
export class RotationBreaker {
  private readonly events: number[] = [];
  private readonly max = 3;
  private readonly windowMs = 300_000;

  record(now: number): boolean {
    this.expiredDelete(now);
    this.events.push(now);
    return this.events.length > this.max;
  }

  private expiredDelete(now: number): void {
    const cutoff = now - this.windowMs;
    while (this.events.length > 0 && this.events[0]! <= cutoff) this.events.shift();
  }
}
