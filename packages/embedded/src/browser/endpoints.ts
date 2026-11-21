import { EmbeddedInvariantError } from "../lib/error";
import type { NativeEndpoint, NativeEndpoints } from "../storage/peer";
import { WasmAddon } from "./addon";
import { Endpoint } from "./endpoint";
import type { Dialed } from "../../../../docs/spec/sync/peers.yaml";

/**
 * The browser module's endpoints, each opened over a store of this worker's module under the
 * device key its slot holds and relayed only ({@link Dialed}): what a session links through in a
 * browser.
 */
export class Endpoints implements NativeEndpoints {
  open(
    store: unknown,
    contract: string,
    schema: string,
    relay: string | undefined,
    reports: (heard: unknown) => void,
  ): NativeEndpoint {
    if (!(store instanceof WasmAddon))
      throw new EmbeddedInvariantError("a browser endpoint opens over the module's own store");
    return Endpoint.open(
      store,
      { contract, schema },
      relay === undefined ? undefined : { url: relay },
      reports,
    );
  }
}
