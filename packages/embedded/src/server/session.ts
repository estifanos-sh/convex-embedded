import { componentsGeneric, type FunctionReference, type UserIdentity } from "convex/server";

import type { Principal } from "../../../../docs/spec/sync/auth/partitions.yaml";

/**
 * Convex Auth's query of the user a session belongs to, at the core's one mount, `auth`: the one
 * component function a replicated handler calls, which the device answers for its own session.
 */
export const GET_SESSION: FunctionReference<"query", "internal"> =
  componentsGeneric().auth.public.getSession;

/**
 * A Convex Auth 2.0 session, the one provider whose token names a session rather than a user
 * ({@link Principal}).
 */
export class Session {
  /**
   * The session `identity`'s token names, when the deployment's own Convex Auth core minted it:
   * its issuer is that core's one mount, `auth`, under the deployment, as `convexAuthProvider`
   * accepts it (`@convex-dev/auth` `server/authProvider.ts`); `undefined` for any other provider.
   */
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
