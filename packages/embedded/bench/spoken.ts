/**
 * The runtime an endpoint of the `nearby` check speaks: its wire contract and schema, the one
 * gate its handshake holds (docs/spec/sync/peers.yaml, Gated).
 */
export interface Runtime {
  readonly contract: string;
  readonly schema: string;
}

/** The runtime every device of the check speaks. */
export const NEARBY: Runtime = { contract: "nearby", schema: "0" };

/** The runtime the stock iroh peers speak (`crates/bench-peer/src/endpoint/stock.rs`, `protocol`). */
export const STOCK: Runtime = { contract: "gate", schema: "0" };

/** The deployment each device's store is started against, which names its device key's slot. */
export const DEPLOYMENT = "https://nearby.invalid";
