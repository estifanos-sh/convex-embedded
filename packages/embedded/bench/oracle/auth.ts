import { queryGeneric } from "convex/server";
import { v } from "convex/values";

/**
 * Convex Auth's `getSession` (`@convex-dev/auth/src/component/public.ts`) with its own argument
 * validator, so a call handing it anything but `{ sessionId }` is refused as the deployment's is
 * (docs/spec/sync/auth/partitions.yaml, Principal); `sessions` answers a session's user.
 */
export const authSession = (sessions: (sessionId: string) => { userId: string } | null) =>
  queryGeneric({
    args: { sessionId: v.string() },
    handler: async (_ctx, { sessionId }) => await Promise.resolve(sessions(sessionId)),
  });
