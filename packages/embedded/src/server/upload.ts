import { ConvexError, v } from "convex/values";
import { mutationGeneric, type RegisteredMutation } from "convex/server";
import type { Infer } from "convex/values";

import { currentRuntime } from "../contract/wire";
import { runtimeRequestValidator } from "./replay";

const uploadRequestValidator = v.object({
  localStorageId: v.string(),
  sha256: v.string(),
  size: v.number(),
  contentType: v.optional(v.string()),
  runtime: runtimeRequestValidator,
});

/** The hosted endpoint that hands an authenticated client an upload URL for one local blob. */
export class Upload {
  readonly mutation: RegisteredMutation<
    "public",
    Infer<typeof uploadRequestValidator>,
    Promise<{ uploadUrl: string }>
  > = mutationGeneric({
    args: uploadRequestValidator,
    returns: v.object({ uploadUrl: v.string() }),
    handler: async (ctx, args) => {
      currentRuntime(args.runtime);
      if ((await ctx.auth.getUserIdentity()) === null) {
        throw new ConvexError("UNAUTHENTICATED");
      }
      assertUploadRequest(args);
      return { uploadUrl: await ctx.storage.generateUploadUrl() };
    },
  });
}

function assertUploadRequest(args: { localStorageId: string; sha256: string; size: number }): void {
  if (args.localStorageId.length === 0) {
    throw new ConvexError({
      code: "EMBEDDED_UPLOAD_INVALID",
      message: "Embedded upload localStorageId must not be empty.",
    });
  }
  if (!/^[0-9a-f]{64}$/.test(args.sha256)) {
    throw new ConvexError({
      code: "EMBEDDED_UPLOAD_INVALID",
      message: "Embedded upload sha256 must be a lowercase 64-character hex digest.",
    });
  }
  if (!Number.isSafeInteger(args.size) || args.size < 0) {
    throw new ConvexError({
      code: "EMBEDDED_UPLOAD_INVALID",
      message: "Embedded upload size must be a nonnegative safe integer.",
    });
  }
}
