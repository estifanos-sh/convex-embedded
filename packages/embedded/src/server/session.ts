import { componentsGeneric, type FunctionReference, type UserIdentity } from "convex/server";

import type { Principal } from "../../../../docs/spec/sync/auth/partitions.yaml";

/** {@link Principal} */
export const GET_SESSION: FunctionReference<"query", "internal"> =
  componentsGeneric().auth.public.getSession;

/** {@link Principal} */
export class Session {
  /** {@link Principal} */
  static decode(
    this: void,
    identity: Pick<UserIdentity, "issuer" | "subject">,
  ): string | undefined {
    const cloud = process.env.CONVEX_CLOUD_URL?.replace(/\/+$/, "");
    return cloud !== undefined && cloud !== "" && identity.issuer === `${cloud}/components/auth`
      ? identity.subject
      : undefined;
  }
}
