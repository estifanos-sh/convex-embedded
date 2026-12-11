/** {@link Ranked} */
import type { Rank } from "./rank";
import type { Ranked } from "../../../../../docs/spec/sync/peers.yaml";

export interface Reset {
  readonly rank: Rank;
  readonly absorbed: boolean;
}

export function stand(resets: readonly Reset[]): Rank | undefined {
  return resets.find((reset) => !reset.absorbed)?.rank;
}
