import { ConvexError, type GenericId } from "convex/values";
import type { GenericDataModel, GenericMutationCtx } from "convex/server";

import { effectReferencesMatch } from "./replay";

type UploadRef = { mutationId: string; ordinal: number };
type MutationStorage = GenericMutationCtx<GenericDataModel>["storage"];

export class UploadCapture {
  private readonly allocated: string[] = [];

  constructor(
    private readonly real: MutationStorage,
    private readonly mutationId: string,
    private readonly expected?: UploadRef[],
  ) {}

  writer(): MutationStorage {
    const real = this.real;
    return {
      generateUploadUrl: async () => {
        const url = await real.generateUploadUrl();
        this.allocated.push(url);
        return url;
      },
      getUrl: (id: GenericId<"_storage">) => real.getUrl(id),
      getMetadata: (id: GenericId<"_storage">) => real.getMetadata(id),
      delete: (id: GenericId<"_storage">) => real.delete(id),
    };
  }

  finish(): void {
    if (!effectReferencesMatch(this.expected, this.mutationId, this.allocated.length)) {
      throw new ConvexError({
        code: "EMBEDDED_UPLOAD_EFFECT",
        message: "Mutation produced missing, reordered, or unexpected upload URLs.",
      });
    }
  }

  urls(): string[] {
    return [...this.allocated];
  }

  settled(): Array<{ ordinal: number; url: string }> {
    return this.allocated.map((url, ordinal) => ({ ordinal, url }));
  }
}
