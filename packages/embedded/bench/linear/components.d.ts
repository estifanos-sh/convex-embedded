/**
 * The Convex Auth components the bench's application mounts (`convex/convex.config.ts`), as
 * Convex's generated API declares a mounted component: the bench's application has no generated
 * API of its own, so this pair is that API's `components` for them alone.
 */
export declare const components: {
  auth: import("@convex-dev/auth/_generated/component.js").ComponentApi<"auth">;
  authPassword: import("@convex-dev/auth/components/password/_generated/component.js").ComponentApi<"authPassword">;
  authUsername: import("@convex-dev/auth/components/username/_generated/component.js").ComponentApi<"authUsername">;
};
