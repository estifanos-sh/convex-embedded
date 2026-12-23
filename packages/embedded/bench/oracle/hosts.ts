/**
 * The product's own client over a runner that only tells what it is handed: a client of each host's
 * kind, one given its runner, as a page's and a thread's are, and one that launches it, as a
 * process's is.
 */
import {
  type ClientState,
  EmbeddedClient,
  type EmbeddedClientOptions,
  type EmbeddedRunner,
} from "../../src/client/client";
import type { FunctionReference } from "../../src/client/functions";
import type { AuthSource } from "../../src/storage/types";
import { Trace } from "../../src/client/trace";
import { Signal } from "../../src/lib/signal";

/** A client that launches `runner` itself, so a call waits for it. */
class Launched extends EmbeddedClient {
  constructor(
    options: EmbeddedClientOptions,
    private readonly launching: EmbeddedRunner,
  ) {
    super(options);
  }

  protected override async launch(): Promise<ClientState> {
    const { launching: runner } = this;
    return await Promise.resolve({
      close: async () => {},
      release: async () => {},
      runner,
      persisted: runner.persisted,
    });
  }
}

export class Hosts {
  /** A client that `launches` its runner or is given it, each call's function and arguments told
   * to `took` and each auth source it installs to `set`. */
  static client(
    launches: boolean,
    took: (ref: FunctionReference, args: unknown) => void,
    set: (source: AuthSource | undefined) => void = () => {},
  ): EmbeddedClient {
    const take = async (ref: FunctionReference, args: unknown) => {
      took(ref, args);
      return await Promise.resolve(null);
    };
    const fields = {
      identity: {
        read: async () => await Promise.resolve(undefined),
        set: async (source: AuthSource | undefined) => {
          set(source);
          await Promise.resolve();
        },
      },
      local: { configured: false },
      persisted: new Signal(true),
      trace: new Trace("oracle"),
      hosted: () => false,
      query: take,
      mutation: take,
      action: take,
      watch: (ref: FunctionReference, args: unknown) => {
        took(ref, args);
        return () => {};
      },
    };
    const runner: EmbeddedRunner = Reflect.apply((input: EmbeddedRunner) => input, undefined, [
      fields,
    ]);
    return launches ? new Launched({}, runner) : new EmbeddedClient({ runner });
  }
}
