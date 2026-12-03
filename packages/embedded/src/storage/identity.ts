import { EmbeddedInvariantError } from "../lib/error";
import type { Host } from "./host";
import type { Performer } from "./performer";
import type { AuthSource } from "./types";

/** The token providers of a store's clients over a host's loop: the core numbers each one. */
export class CoreIdentity {
  constructor(
    private readonly loop: Performer,
    private readonly host: Host,
  ) {}

  async arrive(hosted: boolean): Promise<number> {
    const answer = await this.loop.ask({ kind: "arrive", hosted });
    if (answer.kind !== "provider")
      throw new EmbeddedInvariantError("the core numbered no provider for a client");
    return answer.provider;
  }

  async set(provider: number, source: AuthSource | undefined, fresh: boolean): Promise<void> {
    this.host.provide(provider, source);
    await this.loop.ask({ kind: "auth", provider, source: source !== undefined, fresh });
  }

  retire(provider: number): void {
    this.host.retire(provider);
    this.loop.give({ kind: "retire", provider });
  }

  show(provider: number, visible: boolean): void {
    this.loop.give({ kind: "visibility", provider, visible });
  }
}
