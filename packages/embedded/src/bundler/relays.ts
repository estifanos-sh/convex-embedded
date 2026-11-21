import { EmbeddedDefinitionError } from "../lib/error";

/** The relays of a bundler's `peers.relays`, each an http or https URL. */
export class Relays {
  /** @throws `EMBEDDED_DEFINITION` when a relay is no http or https URL. */
  constructor(readonly urls: readonly string[]) {
    for (const relay of urls)
      if (!/^https?:$/.test(URL.parse(relay)?.protocol ?? ""))
        throw new EmbeddedDefinitionError(
          `The relay ${JSON.stringify(relay)} in \`peers.relays\` is no http or https URL.`,
        );
  }
}
