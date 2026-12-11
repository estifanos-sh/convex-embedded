import { setupConvexAuth } from "@convex-dev/auth/server";
import { setupUsernamePasskey } from "@convex-dev/auth/methods/username-passkey/server";
import { v } from "convex/values";

import { components, internal } from "./_generated/api";
import { env, internalAction, internalMutation } from "./_generated/server";

/**
 * The demo's sign-in: Convex Auth's username and passkey method, its access tokens the
 * deployment's own (`auth.config.ts`). A passkey belongs to `RP_ID` for good, so a deployment
 * serving a domain sets `RP_ID` to it and `RP_ORIGINS` to every origin a ceremony comes from: the
 * site's, `https://<RP_ID>` for iOS, `android:apk-key-hash:<hash>` for Android.
 */
const auth = setupConvexAuth({ component: components.auth });
export const { signOut, refreshSession, isAuthenticated } = auth;

export const {
  startSignInWithUsernamePasskey,
  startAutofillSignInWithUsernamePasskey,
  finishSignUpWithUsernamePasskey,
  finishSignInWithUsernamePasskey,
} = setupUsernamePasskey(auth, {
  component: components.authPasskey,
  usernameComponent: components.authUsername,
  rpId: env.RP_ID ?? "localhost",
  origin: (env.RP_ORIGINS ?? "http://localhost:5173").split(",").map((origin) => origin.trim()),
}).attachUserCallbacks({ createUser: internal.auth.createUser });

/**
 * A new passkey account's user. Its username is stored only after this returns, in the same
 * sign-up (`finishSignUpWithUsernamePasskey`), so it is read once that commits (`named`).
 */
export const createUser = internalMutation({
  args: { method: v.object({ name: v.literal("usernamePasskey"), profile: v.object({}) }) },
  returns: v.id("users"),
  handler: async (ctx) => {
    const user = await ctx.db.insert("users", {});
    await ctx.scheduler.runAfter(0, internal.auth.named, { user });
    return user;
  },
});

/**
 * Hands `user`'s username to their `people` row: a replicated mutation reads no component but
 * Convex Auth's sessions (`docs/spec/runtime/dispatch.yaml`, Nested), so the username is read here.
 */
export const named = internalAction({
  args: { user: v.id("users") },
  returns: v.null(),
  handler: async (ctx, { user }) => {
    const name = await ctx.runQuery(components.authUsername.public.getUsername, { userId: user });
    if (name !== null) await ctx.runMutation(internal.people.name, { user, name });
    return null;
  },
});
