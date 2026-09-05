import { errorMessage } from "../lib/error";

export const REMOTE_CLIENT_RETIRED_PREFIX = "remote client retired:";

const REMOTE_DEPLOYMENT_MISMATCH_PREFIX = "remote deployment mismatch:";

export function isRemoteDeploymentMismatch(error: unknown): boolean {
  return errorMessage(error).startsWith(REMOTE_DEPLOYMENT_MISMATCH_PREFIX);
}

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
