import type { DocumentByName } from "convex/server";
import { ConvexError, type GenericId, type Infer } from "convex/values";
import { getAuthUserId } from "@convex-dev/auth/server";

import type { DataModel, QueryCtx } from "../_embedded/spaces";
import type { roleValidator } from "../schema";
import { read as readTime } from "../time";

export type Role = Infer<typeof roleValidator>;

type Member = DocumentByName<DataModel, "members">;

const RANK: Record<Role, number> = { viewer: 0, editor: 1, owner: 2 };

/**
 * The signed-in caller's principal, the Convex Auth user its session belongs to
 * (`docs/spec/sync/auth/partitions.yaml`, Principal), and their name, or `UNAUTHENTICATED`. A
 * user the deployment has not named yet (`people.ts`, `name`) is named by their principal.
 */
export async function caller(
  ctx: Pick<QueryCtx, "auth" | "db" | "runQuery">,
): Promise<{ user: string; name: string }> {
  const user = await getAuthUserId(ctx);
  if (user === null) throw new ConvexError({ code: "UNAUTHENTICATED" });
  const person = await ctx.db
    .query("people")
    .withIndex("by_user", (q) => q.eq("user", user))
    .unique();
  return { user, name: person?.name ?? user };
}

/**
 * The stamp a write carries inside the row it already writes: now, and the writing member. A
 * device's replay of a peer's write runs as that peer, so it stamps its own author.
 */
export function edited(writer: Member): { editedAt: number; editedBy: string } {
  return { editedAt: readTime(), editedBy: writer.user };
}

/** The caller's membership of `space`, or `null`. */
export async function membership(
  ctx: Pick<QueryCtx, "auth" | "db" | "runQuery">,
  space: GenericId<"spaces">,
): Promise<Member | null> {
  const user = await getAuthUserId(ctx);
  if (user === null) return null;
  return await ctx.db
    .query("members")
    .withIndex("by_space_and_user", (q) => q.eq("space", space).eq("user", user))
    .unique();
}

/**
 * The kind of `space`, which decides whether a write's value is plain or sealed. Every write of a
 * value checks it here, never trusting the device's own guess: a plain value written into a
 * private space would reach the deployment as plaintext (docs/spec/fields/sealed.yaml, Blind).
 */
export async function kind(
  ctx: Pick<QueryCtx, "db">,
  space: GenericId<"spaces">,
): Promise<"shared" | "private"> {
  const row = await ctx.db.get(space);
  if (row === null) throw new ConvexError({ code: "NOT_FOUND", id: space });
  return row.kind;
}

/**
 * The caller's membership of `space` holding at least `role`. A space the caller is no member of
 * answers `NOT_FOUND`, as Convex's own examples do, so a query discloses nothing of it
 * (principles.Authorization).
 */
export async function member(
  ctx: Pick<QueryCtx, "auth" | "db" | "runQuery">,
  space: GenericId<"spaces">,
  role: Role,
): Promise<Member> {
  const found = await membership(ctx, space);
  if (found === null) throw new ConvexError({ code: "NOT_FOUND", id: space });
  if (RANK[found.role] < RANK[role]) throw new ConvexError({ code: "FORBIDDEN", role });
  return found;
}
