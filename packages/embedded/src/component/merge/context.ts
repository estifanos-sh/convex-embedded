import type { DataModelFromSchemaDefinition, GenericMutationCtx } from "convex/server";

import { leafGroupId, resolveClaimedContext } from "../../merge/context";
import schema from "../schema";
import type { UpdateFrame } from "./engine";

type DataModel = DataModelFromSchemaDefinition<typeof schema>;
type MutationCtx = GenericMutationCtx<DataModel>;
type Field = DataModel["fields"]["document"];

/** One frame of an update with the height the field's clock places it at. */
export type PlacedFrame = UpdateFrame & { readonly groupId: string; readonly height: bigint };

export type Placement =
  | { kind: "placed"; frames: PlacedFrame[] }
  | { kind: "deferred" }
  | { kind: "refused"; reason: string };

/**
 * Place an update's frames on the field's clock.
 *
 * The clock is the `groups` table: one row per applied group, written once. A frame's context
 * is proven by reading exactly the rows its leaves name — each must be a group this field
 * applied at the height the leaf claims, and the leaves must digest to the root the frame
 * carries. Nothing else of the field is read, so pushes appending concurrently to one field
 * touch disjoint rows. A leaf naming a group the field has not applied is early, not wrong: its
 * author's earlier push is still outstanding, and the frame is deferred rather than refused.
 * Frames later in one update may stand on frames earlier in it.
 */
export async function placeUpdate(
  ctx: MutationCtx,
  field: Field,
  frames: readonly UpdateFrame[],
): Promise<Placement> {
  const epoch = BigInt(field.epoch);
  const heights = new Map<string, bigint>();
  const placed: PlacedFrame[] = [];
  const groupRow = (groupId: string) =>
    ctx.db
      .query("groups")
      .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("groupId", groupId),
      )
      .unique();
  for (const frame of frames) {
    const { decoded } = frame;
    if (decoded.group.epoch !== epoch.toString()) {
      return { kind: "refused", reason: "group epoch differs from the field's" };
    }
    const groupId = decoded.group.id;
    if (heights.has(groupId)) return { kind: "refused", reason: "group identity repeats" };
    const leafIds = decoded.context.map(leafGroupId).filter((id) => !heights.has(id));
    const [spent, ...leaves] = await Promise.all([
      groupRow(groupId),
      ...leafIds.map((id) => groupRow(id)),
    ]);
    if (spent !== null) return { kind: "refused", reason: "group identity already spent" };
    for (const [index, leaf] of leaves.entries()) {
      if (leaf === null) return { kind: "deferred" };
      heights.set(leafIds[index]!, leaf.height);
    }
    const context = resolveClaimedContext(epoch, decoded.contextRootHex, decoded.context, (id) =>
      heights.get(id),
    );
    if (context === undefined) return { kind: "refused", reason: "context does not resolve" };
    heights.set(groupId, context.height);
    placed.push({ ...frame, groupId, height: context.height });
  }
  return { kind: "placed", frames: placed };
}
