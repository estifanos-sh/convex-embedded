/**
 * What a client tells its application while its provider waits for another account's to leave the
 * session (docs/spec/runtime/kernel.yaml, Admitted; docs/spec/sync/status.yaml, Paused): `paused`
 * reads `account` until the wait ends, and none once its source is cleared, while its held token
 * and `onChange` stay as the provider's sign-in left them, which a refusal after the wait still
 * changes, clearing the source the refusal names and no later one before `onChange` hears it
 * (docs/spec/sync/auth/switch.yaml, Refused).
 */
import type { EmbeddedClient } from "../../src/client/client";
import type { AuthSource } from "../../src/storage/types";
import { Hosts } from "./hosts";

export class Waited {
  readonly #failures: string[] = [];
  readonly #heard: boolean[] = [];
  #sources: (source: AuthSource) => void = () => {};
  #handed: AuthSource | undefined;
  readonly #client: EmbeddedClient = Hosts.client(
    false,
    () => {},
    (source) => {
      this.#handed = source;
      if (source !== undefined) this.#sources(source);
    },
  );

  /** A source `set` with a token, once its client reads it and the core admits it. */
  async #signed(): Promise<AuthSource> {
    const { promise, resolve } = Promise.withResolvers<AuthSource>();
    this.#sources = resolve;
    this.#client.setAuth(
      async () => await Promise.resolve("token"),
      (authenticated) => {
        this.#heard.push(authenticated);
        if (!authenticated && this.#handed !== undefined)
          this.#failures.push("a refused source is still the core's as onChange hears of it");
      },
    );
    const source = await promise;
    source.take(await source.token(false));
    source.change({ kind: "signed", authenticated: true });
    return source;
  }

  #expect(after: string, paused: string | null, token: boolean, heard: boolean[]): void {
    const client = this.#client;
    const got = { paused: client.paused(), token: client.getAuth() !== undefined };
    const told = JSON.stringify(this.#heard);
    if (got.paused !== paused || got.token !== token || told !== JSON.stringify(heard))
      this.#failures.push(
        `after ${after} the client reads paused ${String(got.paused)}, ${got.token ? "a" : "no"} token and onChange ${told}, where ${String(paused)}, ${token ? "a" : "no"} token and ${JSON.stringify(heard)}`,
      );
  }

  /** Each way a client's account wait told its application otherwise. */
  async run(): Promise<string[]> {
    const first = await this.#signed();
    this.#expect("admission", null, true, [true]);
    first.change({ kind: "account", waits: true });
    this.#expect("the account wait began", "account", true, [true]);
    first.change({ kind: "account", waits: false });
    this.#expect("the account wait ended", null, true, [true]);
    first.change({ kind: "account", waits: true });
    this.#client.clearAuth();
    this.#expect("clear during the account wait", null, false, [true]);
    const second = await this.#signed();
    second.change({ kind: "account", waits: true });
    second.change({ kind: "account", waits: false });
    first.change({ kind: "signed", authenticated: false });
    this.#expect("a late refusal of the source before", null, true, [true, true]);
    if (this.#handed !== second)
      this.#failures.push("a late refusal of the source before clears the one set since");
    second.change({ kind: "signed", authenticated: false });
    this.#expect("a refusal once the account wait ended", null, false, [true, true, false]);
    await this.#client.close();
    return this.#failures;
  }
}
