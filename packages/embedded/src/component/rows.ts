import { v } from "convex/values";

import { stateRefused } from "../contract/wire";
import { Secret } from "./sequenced/secret";
import { Contract } from "./contract";
import { query } from "./server";
import type { Priced, Sealed } from "../../../../docs/spec/sync/pages.yaml";
import type { Hosted, Refused } from "../../../../docs/spec/sync/reset.md";

export const experimental_reuseContext = true;

const keysValidator = () => v.object({ caps: v.bytes() });

/** {@link Sealed} */
const keys = (row: Contract["row"]): { caps: ArrayBuffer } => {
  const caps = Secret.decode(row)?.caps;
  if (caps === undefined) throw Contract.unsealed();
  return { caps: caps.slice().buffer };
};

/** {@link Sealed}, {@link Hosted} */
export const span = query({
  get args() {
    return {};
  },
  get returns() {
    return keysValidator();
  },
  handler: async (ctx) => keys((await Contract.open(ctx.db)).row),
});

/** {@link Sealed}, {@link Refused}, {@link Priced} */
export const page = query({
  get args() {
    return {};
  },
  get returns() {
    return keysValidator();
  },
  handler: async (ctx) => {
    const contract = await Contract.open(ctx.db);
    if ((await contract.stance()) !== "current") throw stateRefused();
    return keys(contract.row);
  },
});
