import { LIMITS } from "../../src/lib/limits";
import type { Paged } from "../../../../docs/spec/sync/keys.yaml";

/** {@link Paged}: an append's kind, by what its rows are. */
export type Call = "root" | "add" | "wrap" | "key";
/** {@link Paged}: the index ranges a call of each kind reads besides its rows, as the device
 * states them (`crates/kernel/src/handlers/meter.rs`, `Appending`): a call's log's head, the
 * caller's account and standing, the signer's seat and the anchor's log; a page of `Add`s the
 * head's rewrite and a successor's keyring and `Succeeds` entry; a staging's page its staging, the
 * device's live staging, the staging's rewrite and the generation's entry; a `Key`'s call the
 * head's rewrite, the log's tip, the staging's three, the row's keyrings three times and a
 * successor's first its keyring, `Succeeds` entry, prefix, signer's account seat, account and
 * that keyring's rewrite. A root's own call, which rides the replay, its head, its owner's log,
 * the row's keyrings twice, the signer's seat, its member's standing and its head's rewrite. */
export const OWN: Record<Call, number> = { root: 7, add: 8, wrap: 9, key: 19 };
/** {@link Paged}: the index ranges a row reads at most. */
export const ROW = 4;
/** {@link Paged}: the rows a call of each kind carries, what Convex's index ranges leave past its
 * own at {@link ROW} a row. */
export const ROWS: Record<Call, number> = {
  root: 1,
  add: Math.floor((LIMITS.indexRanges - OWN.add) / ROW),
  wrap: Math.floor((LIMITS.indexRanges - OWN.wrap) / ROW),
  key: Math.floor((LIMITS.indexRanges - OWN.key) / ROW),
};
