import { type Infer, v } from "convex/values";

import { versionValidator } from "../component/chunked/version";
import { roomUnitValidator } from "../component/room";
import { audienceHandleValidator } from "../component/senders";
import { kindValidator } from "../component/chunked/kind";
import { revisedValidator } from "../lib/write";
import { documentValidator } from "../schema/embedded";
import { cancelValidator, deferralValidator } from "./audiences";
import { Paged, pagedValidator } from "./paged";
import { pushedRunValidator } from "./pushed";
import { claimValidator } from "./stored";
import { cellValidator } from "./watched";
import type { Hold } from "../../../../docs/spec/fields/log.yaml";
import type { Framed, Nested } from "../../../../docs/spec/mutations/nested.yaml";
import type { Sent } from "../../../../docs/spec/sync/push.yaml";
import type { Superseded } from "../../../../docs/spec/sync/peers.yaml";

/** {@link Hold} */
export const heldWriteValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    field: v.string(),
    kind: kindValidator(),
    rest: v.number(),
    before: v.object({
      value: v.any(),
      entry: v.optional(versionValidator()),
      absent: v.optional(v.literal(true)),
    }),
    written: v.union(
      v.object({ kind: v.literal("value"), value: v.any() }),
      v.object({ kind: v.literal("removed") }),
    ),
    restored: v.optional(v.literal(true)),
    /** docs/spec/fields/merge.yaml, Mirrored */
    of: v.optional(v.string()),
  });
export type HeldWrite = Infer<ReturnType<typeof heldWriteValidator>>;

/** docs/spec/fields/base.yaml, Restart */
export interface Typed {
  readonly table: string;
  readonly field: string;
  readonly digest: string;
}

/** docs/spec/fields/sealed.yaml, Attached */
export const attachedValidator = () =>
  v.object({ storageId: v.string(), table: v.string(), row: v.string(), place: v.string() });

/** {@link Hold}, {@link Superseded} */
export const ranValidator = () =>
  v.object({
    inserts: v.array(v.object({ table: v.string(), id: v.string() })),
    schedules: v.array(v.string()),
    uploads: v.array(v.string()),
    revisions: v.array(revisedValidator()),
    removed: v.boolean(),
    held: v.array(heldWriteValidator()),
    files: v.array(claimValidator()),
    /** docs/spec/fields/sealed.yaml, Rooted */
    audiences: v.array(deferralValidator()),
    cancelled: v.array(cancelValidator()),
    dropped: v.array(
      v.object({
        table: v.string(),
        rowId: v.string(),
        fields: v.array(v.string()),
        /** docs/spec/mutations/revisions.yaml, Displaced */
        row: v.optional(documentValidator()),
      }),
    ),
    senders: v.array(audienceHandleValidator()),
    /** docs/spec/sync/keys.yaml, Borne */
    sealing: v.array(v.string()),
    /** docs/spec/fields/sealed.yaml, Attached */
    attached: v.array(attachedValidator()),
    /** docs/spec/fields/sealed.yaml, Rooted */
    admitted: v.array(v.object({ table: v.string(), id: v.string() })),
    /** docs/spec/sync/keys.yaml, Told */
    removals: v.array(
      v.object({ members: v.string(), member: v.string(), audience: v.string(), user: v.string() }),
    ),
    /** docs/spec/mutations/revisions.yaml, Unwritten */
    touched: v.array(v.string()),
    room: v.optional(
      v.object({ units: v.array(roomUnitValidator()), read: v.array(cellValidator()) }),
    ),
  });
export type Ran = Infer<ReturnType<typeof ranValidator>>;

/** {@link Sent} */
export const ranPagesValidator = () => {
  const fields = ranValidator().fields;
  const { inserts, schedules, uploads, revisions, held, files, audiences, dropped } = fields;
  const { cancelled } = fields;
  const { senders, room, removed, attached, admitted, sealing, removals, touched } = fields;
  return v.object({
    removed,
    inserts: pagedValidator(inserts.element),
    schedules: pagedValidator(schedules.element),
    uploads: pagedValidator(uploads.element),
    revisions: pagedValidator(revisions.element),
    held: pagedValidator(held.element),
    files: pagedValidator(files.element),
    audiences: pagedValidator(audiences.element),
    cancelled: pagedValidator(cancelled.element),
    dropped: pagedValidator(dropped.element),
    senders: pagedValidator(senders.element),
    attached: pagedValidator(attached.element),
    admitted: pagedValidator(admitted.element),
    sealing,
    removals: pagedValidator(removals.element),
    touched: pagedValidator(touched.element),
    room,
  });
};
export type RanPages = Infer<ReturnType<typeof ranPagesValidator>>;

type Unpaged = "removed" | "sealing" | "room";

/** {@link Sent}; a nested mutation's part as it crosses to its caller, each list in pages. */
export class PagedRan {
  static encode(this: void, ran: Ran): RanPages {
    const { removed, sealing, room, ...lists } = ran;
    return { ...PagedRan.#each(lists, Paged.encode), removed, sealing, room };
  }

  static decode(this: void, pages: RanPages): Ran {
    const { removed, sealing, room, ...lists } = pages;
    return {
      ...PagedRan.#each(lists, Paged.decode),
      removed,
      sealing,
      ...(room === undefined ? {} : { room }),
    };
  }

  static #each(lists: Omit<Ran, Unpaged>, page: typeof Paged.encode): Omit<RanPages, Unpaged>;
  static #each(lists: Omit<RanPages, Unpaged>, page: typeof Paged.decode): Omit<Ran, Unpaged>;
  static #each(
    lists: Omit<Ran, Unpaged> | Omit<RanPages, Unpaged>,
    page: (list: readonly never[]) => unknown,
  ): object {
    return Object.fromEntries(Object.entries(lists).map(([name, list]) => [name, page(list)]));
  }
}

/** {@link Nested}, {@link Framed} */
export const nestedWriteValidator = () =>
  v.object({
    places: v.array(v.object({ table: v.string(), count: v.number() })),
    run: v.optional(pushedRunValidator()),
    loaded: v.optional(v.string()),
  });
export type NestedWrite = Infer<ReturnType<typeof nestedWriteValidator>>;
