import { EmbeddedInvariantError } from "../lib/error";
import type { Host } from "./host";
import type { Performer } from "./performer";
import type { AuthSource } from "./types";
import type { Receivers } from "../../../../docs/spec/runtime/port.yaml";
import type { Providers } from "../../../../docs/spec/runtime/calls.yaml";

/** {@link Receivers} {@link Providers} */
export class CoreIdentity {
  constructor(
    private readonly loop: Performer,
    private readonly host: Host,
  ) {}

  async arrive(hosted: boolean): Promise<number> {
    const answer = await this.loop.ask({ kind: "arrive", hosted });
    if (answer.kind !== "provider")
      throw new EmbeddedInvariantError("the core numbered no provider for a client");
    this.host.provide(answer.provider, undefined);
    this.loop.applying = answer.provider;
    return answer.provider;
  }

  async set(provider: number, source: AuthSource | undefined, fresh: boolean): Promise<void> {
    this.host.provide(provider, source);
    const sourced = source?.sourced() ?? "none";
    await this.loop.ask({ kind: "auth", provider, source: sourced, fresh });
  }

  retire(provider: number): void {
    this.host.retire(provider);
    this.loop.give({ kind: "retire", provider });
  }

  // docs/spec/runtime/kernel.yaml, Acked
  applied(provider: number, landed: number): void {
    this.loop.give({ kind: "applied", provider, landed });
  }

  show(provider: number, visible: boolean): void {
    this.loop.give({ kind: "visibility", provider, visible });
  }
}
