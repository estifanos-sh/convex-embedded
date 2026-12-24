import type { Validators } from "../../../../docs/spec/mutations/revisions.yaml";
import { type Infer, v } from "convex/values";

import { EMBEDDED_ERROR_CODES } from "./codes";

/** {@link Validators} */
export const revisionStandingValidator = v.union(
  v.literal("savepoint"),
  v.literal("replaced"),
  v.literal("displaced"),
  v.literal("delete"),
);

/** {@link Validators} */
export const revisionOriginValidator = v.union(
  v.literal("rejected"),
  ...revisionStandingValidator.members,
);

/** {@link Validators} */
export const revisionCodeValidator = v.union(
  ...Object.keys(EMBEDDED_ERROR_CODES)
    .filter((code): code is keyof typeof EMBEDDED_ERROR_CODES => code in EMBEDDED_ERROR_CODES)
    .map((code) => v.literal(code)),
);

/** {@link Validators} */
export const revisionStatusValidator = v.union(v.literal("active"), v.literal("retained"));

/** {@link Validators} */
export const revisionFields = {
  revId: v.string(),
  mutationId: v.string(),
  origin: revisionOriginValidator,
  status: revisionStatusValidator,
  parentRevId: v.string().optional(),
  createdAt: v.number(),
  code: revisionCodeValidator.optional(),
  data: v.any().optional(),
};

/** {@link Validators} */
export const revisionCalledValidator = v.object({ path: v.string(), args: v.any() });

/** {@link Validators} */
export const revisionRowValidator = v.object({
  ...revisionFields,
  subject: v.literal("row"),
  table: v.string(),
  rowId: v.string(),
  deleted: v.boolean(),
  /** docs/spec/mutations/revisions.yaml, Scope */
  scope: v.string().optional(),
  value: v.any().optional(),
  /** docs/spec/mutations/revisions.yaml, Called */
  call: revisionCalledValidator.optional(),
});

/** {@link Validators} */
export const revisionCallValidator = v.object({
  ...revisionFields,
  subject: v.literal("call"),
  path: v.string(),
});

/** {@link Validators} */
export const revisionValidator = v.union(revisionRowValidator, revisionCallValidator);

/** {@link Validators} */
export const revisionPageValidator = v.object({
  page: v.array(revisionRowValidator),
  isDone: v.boolean(),
  continueCursor: v.string(),
  splitCursor: v.optional(v.union(v.string(), v.null())),
  pageStatus: v.optional(
    v.union(v.literal("SplitRecommended"), v.literal("SplitRequired"), v.null()),
  ),
});

/** {@link Validators} */
export const revisionNoticeValidator = v.object({ place: v.string(), refusal: revisionValidator });

/** {@link Validators} */
export const revisionRefusedPageValidator = v.object({
  ...revisionPageValidator.fields,
  page: v.array(revisionNoticeValidator),
});

/** {@link Validators} */
export const revisionPlacedPageValidator = v.object({
  ...revisionPageValidator.fields,
  page: v.array(revisionValidator),
});

/** {@link Validators} */
export type EmbeddedRevision = Infer<typeof revisionValidator>;

/** {@link Validators} */
export type EmbeddedRowRevision = Infer<typeof revisionRowValidator>;

/** {@link Validators} */
export type EmbeddedNotice = Infer<typeof revisionNoticeValidator>;

/** {@link Validators} */
export type EmbeddedCallRevision = Infer<typeof revisionCallValidator>;
