import type { DocumentByName } from "convex/server";
import { ConvexError, type GenericId, type Infer } from "convex/values";

import type { DataModel, QueryCtx } from "../_embedded/spaces";
import type { roleValidator } from "../schema";
import { ISSUER } from "../../lib/signin";

export type Role = Infer<typeof roleValidator>;

type Member = DocumentByName<DataModel, "members">;

const RANK: Record<Role, number> = { viewer: 0, editor: 1, owner: 2 };

/**
 * The principal the demo's sign-in names for `name`: Convex's `tokenIdentifier` of the token
 * `lib/signin.ts` signs, which the keyrings key an account on
 * (`docs/spec/sync/auth/partitions.yaml`, Principal), so an invite by name reaches that account.
 */
export function principal(name: string): string {
  return `${ISSUER}|${name.trim().toLowerCase()}`;
}

/** The signed-in caller's principal and name, or `UNAUTHENTICATED`. */
export async function caller(ctx: Pick<QueryCtx, "auth">): Promise<{ user: string; name: string }> {
  const identity = await ctx.auth.getUserIdentity();
  if (identity === null) throw new ConvexError({ code: "UNAUTHENTICATED" });
  return {
    user: identity.tokenIdentifier,
    name: identity.name ?? identity.subject,
  };
}

/** The caller's membership of `space`, or `null`. */
export async function membership(
  ctx: Pick<QueryCtx, "auth" | "db">,
  space: GenericId<"spaces">,
): Promise<Member | null> {
  const identity = await ctx.auth.getUserIdentity();
  if (identity === null) return null;
  return await ctx.db
    .query("members")
    .withIndex("by_space_and_user", (q) =>
      q.eq("space", space).eq("user", identity.tokenIdentifier),
    )
    .unique();
}

/**
 * The caller's membership of `space` holding at least `role`. A space the caller is no member of
 * answers `NOT_FOUND`, as Convex's own examples do, so a query discloses nothing of it
 * (principles.Authorization).
 */
export async function member(
  ctx: Pick<QueryCtx, "auth" | "db">,
  space: GenericId<"spaces">,
  role: Role,
): Promise<Member> {
  const found = await membership(ctx, space);
  if (found === null) throw new ConvexError({ code: "NOT_FOUND", id: space });
  if (RANK[found.role] < RANK[role]) throw new ConvexError({ code: "FORBIDDEN", role });
  return found;
}
