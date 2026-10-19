import type { Host } from "./host";
import type { Performer } from "./performer";
import type { AuthSource } from "./types";

/** The application's token providers over a host's loop: each install one input to the core. */
export class CoreIdentity {
  constructor(
    private readonly loop: Performer,
    private readonly host: Host,
  ) {}

  install(
    provider: number,
    source: AuthSource | undefined,
    replaces: number | undefined,
    hosted: boolean,
  ): void {
    this.host.provide(provider, source, replaces);
    this.loop.give({
      kind: "auth",
      provider,
      source: source !== undefined,
      ...(replaces === undefined ? {} : { replaces }),
      hosted,
    });
  }

  retire(provider: number): void {
    this.host.retire(provider);
    this.loop.give({ kind: "retire", provider });
  }
}
