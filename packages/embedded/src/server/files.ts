import type { GenericDataModel, GenericQueryCtx } from "convex/server";
import type { Infer } from "convex/values";

import { unbase64 } from "../lib/base64";
import { Hex } from "../lib/digest";
import type { pageFileValidator } from "../lib/read";
import type { Seal } from "../component/seal";
import type { Disclosed } from "./asked";
import type { Bounds } from "./bounds";
import type { Installation } from "./installation";
import type { Rows } from "../../../../docs/spec/files/hosted.yaml";
import type { Named } from "../../../../docs/spec/fields/sealed.yaml";
import type { Caller } from "../../../../docs/spec/sync/pages.yaml";

type PageFile = Infer<ReturnType<typeof pageFileValidator>>;
type Reader = Pick<
  GenericQueryCtx<GenericDataModel>,
  "auth" | "db" | "storage" | "meta" | "runQuery"
>;

/** {@link Rows} */
export class Files {
  constructor(
    private readonly ctx: Reader,
    private readonly installation: Installation,
    private readonly bounds: Bounds,
  ) {}

  /** {@link Rows} */
  async read(disclosed: readonly Disclosed[]): Promise<PageFile[]> {
    const seals = await this.#seals(
      disclosed.flatMap(({ kind, storageId }) => (kind === "served" ? [storageId] : [])),
    );
    const files: PageFile[] = [];
    for (const held of disclosed) {
      const { storageId } = held;
      const id = this.ctx.db.system.normalizeId("_storage", storageId);
      if (id === null) continue;
      if (held.kind === "gone") {
        files.push({ storageId, file: null });
        continue;
      }
      const document = await this.ctx.db.system.get("_storage", id);
      if (document === null) continue;
      const seal = seals.get(storageId);
      const url = seal === undefined ? null : await this.ctx.storage.getUrl(id);
      files.push({
        storageId,
        file: {
          /** docs/spec/files/storage.yaml, Digest */
          sha256: Hex.encode(unbase64(document.sha256)),
          size: document.size,
          ...(typeof document.contentType === "string"
            ? { contentType: document.contentType }
            : {}),
          ...(held.dated ? { creationTime: Math.floor(document._creationTime) } : {}),
          ...(url === null || seal === undefined ? {} : { served: { url, seal } }),
        },
      });
    }
    return files;
  }

  /** {@link Named}, {@link Caller} */
  async #seals(served: readonly string[]): Promise<Map<string, Seal>> {
    const seals = await this.#sealed(served);
    const sealed = served.filter((storageId) => seals.get(storageId) !== "plain");
    if (sealed.length === 0) return seals;
    const caller = (await this.bounds.principal(this.ctx))?.name;
    return caller === undefined
      ? seals
      : new Map([...seals, ...(await this.#sealed(sealed, caller))]);
  }

  async #sealed(storageIds: readonly string[], caller?: string): Promise<Map<string, Seal>> {
    if (storageIds.length === 0) return new Map();
    const read = await this.ctx.runQuery(this.installation.component.protocol.seals, {
      ...(caller === undefined ? {} : { caller }),
      storageIds: [...storageIds],
      page: true,
    });
    return new Map(storageIds.map((storageId, at) => [storageId, read[at] ?? "sealed"]));
  }
}
