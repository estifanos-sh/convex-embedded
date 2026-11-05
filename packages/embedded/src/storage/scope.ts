import { EmbeddedInvariantError } from "../lib/error";
import type { Attach, ScopeSurface } from "./binding";
import type { Fate } from "./call";
import type { Host } from "./host";
import type { Lifecycle } from "./lifecycle";
import type { Performer } from "./performer";

/** The workers of the store's scope over a host's loop: the core judges each one. */
export class CoreScope implements ScopeSurface {
  readonly fence: ScopeSurface["fence"];

  constructor(
    private readonly loop: Performer,
    private readonly host: Host,
    lifecycle: Lifecycle,
  ) {
    this.fence = { write: (floor, leader) => lifecycle.fence(floor, leader) };
  }

  async attach(worker: string, attach: Attach): Promise<{ provider: number; fates: Fate[] }> {
    const answer = await this.loop.ask({ kind: "attach", worker, ...attach });
    if (answer.kind !== "attached") throw new EmbeddedInvariantError("the core attached no worker");
    return { provider: answer.provider, fates: answer.fates };
  }

  ack(client: string, mutationIds: readonly string[]): void {
    if (mutationIds.length > 0)
      this.loop.give({ kind: "ack", client, mutationIds: [...mutationIds] });
  }

  keep(client: string, mutationIds: readonly string[]): void {
    this.loop.give({ kind: "keep", client, mutationIds: [...mutationIds] });
  }

  gone(worker: string, provider: number | undefined): void {
    if (provider !== undefined) this.host.retire(provider);
    this.loop.give({ kind: "gone", worker });
  }

  ended(client: string): void {
    this.loop.give({ kind: "ended", client });
  }

  heard(fence: string, leader: string): void {
    this.loop.give({ kind: "heard", fence, leader });
  }

  attended(listener: (client: string) => void): () => void {
    return this.host.attended(listener);
  }

  deposed(listener: (error: Error) => void): () => void {
    return this.host.deposed(listener);
  }
}
