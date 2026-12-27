import type { GenericDataModel, GenericMutationCtx } from "convex/server";
import type { GenericId } from "convex/values";

import type { EmbeddedComponent } from "./define";
import type { Ran } from "./ran";
import type { Stored } from "./stored";
import type { Deployment } from "../../../../docs/spec/mutations/replay.yaml";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";

type Ctx = Pick<GenericMutationCtx<GenericDataModel>, "storage" | "runMutation">;
type Storage = GenericMutationCtx<GenericDataModel>["storage"];

/** {@link Deployment}; `ctx.storage` of a write, which records each upload URL and forgets a
 * deleted file. */
export class Uploaded implements Storage {
  constructor(
    private readonly ctx: Ctx,
    private readonly component: EmbeddedComponent,
    private readonly effects: Pick<Ran, "uploads" | "removed">,
    /** docs/spec/files/storage.yaml, Replayed */
    private readonly stored?: Stored,
  ) {}

  readonly getUrl = async (id: GenericId<"_storage">) => await this.ctx.storage.getUrl(id);

  readonly getMetadata = async (id: GenericId<"_storage">) =>
    await this.ctx.storage.getMetadata(id);

  readonly get = async (id: GenericId<"_storage">) => await this.ctx.storage.get(id);

  readonly store = async (blob: Blob, options?: { sha256?: string }) =>
    await (this.stored?.store(blob, options) ?? this.ctx.storage.store(blob, options));

  readonly generateUploadUrl = async () => {
    const url = await this.ctx.storage.generateUploadUrl();
    this.effects.uploads.push(url);
    return url;
  };

  readonly delete = async (id: GenericId<"_storage">) => {
    this.effects.removed = true;
    /** {@link Guarded} */
    await this.ctx.runMutation(this.component.protocol.forget, { storageId: id });
    await this.ctx.storage.delete(id);
  };
}
