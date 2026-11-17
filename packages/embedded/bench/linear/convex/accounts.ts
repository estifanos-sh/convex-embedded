import { anyApi, internalMutationGeneric } from "convex/server";
import { v } from "convex/values";
import { setupConvexAuth } from "@convex-dev/auth/server";
import { setupUsernamePassword } from "@convex-dev/auth/methods/username-password/server";

import { components } from "../components";

/**
 * Convex Auth 2.0's username and password sign-in, which the `principal` check signs in with
 * (`bench/principal.ts`): each session's token names the session, and `getAuthUserId` its user.
 */
export const createUser = internalMutationGeneric({
  args: { method: v.object({ name: v.literal("usernamePassword"), profile: v.object({}) }) },
  returns: v.id("users"),
  handler: async (ctx) => await ctx.db.insert("users", {}),
});

const auth = setupConvexAuth({ component: components.auth });
export const { signOut, refreshSession, isAuthenticated } = auth;

export const { signUpWithUsernamePassword, signInWithUsernamePassword } = setupUsernamePassword(
  auth,
  { component: components.authPassword, usernameComponent: components.authUsername },
).attachUserCallbacks({ createUser: anyApi.accounts.createUser });
