import type { BlobUrlSurface, FileMetadata } from "../storage/types";
import type { Urls } from "../../../../docs/spec/queries/watches.yaml";
import type { Minted } from "../../../../docs/spec/runtime/client.yaml";

/** {@link Minted} {@link Urls} */
export class Objects {
  private readonly urls = new Map<string, string>();
  private readonly locals = new Map<string, string>();
  private readonly minting = new Map<string, Promise<string | undefined>>();
  private readonly holders = new Map<string, number>();
  private readonly pinned = new Set<string>();

  constructor(private readonly minted: BlobUrlSurface) {}

  /** {@link Minted} */
  async open(file: FileMetadata, pinned: boolean): Promise<string | undefined> {
    const local = file.storageId;
    if (pinned) this.pinned.add(local);
    const held = this.urls.get(local);
    if (held !== undefined) return held;
    let minting = this.minting.get(local);
    if (minting === undefined) {
      minting = this.minted.write(file).then((url) => {
        this.minting.delete(local);
        if (url === undefined) return undefined;
        // docs/spec/runtime/client.yaml, Minted
        if (!this.pinned.has(local) && !this.holders.has(local)) {
          this.minted.delete(url);
          return undefined;
        }
        this.urls.set(local, url);
        this.locals.set(url, local);
        return url;
      });
      this.minting.set(local, minting);
    }
    return await minting;
  }

  named(url: string): string | undefined {
    return this.locals.get(url);
  }

  /** {@link Minted} */
  hold(locals: Iterable<string>): void {
    for (const local of locals) this.holders.set(local, (this.holders.get(local) ?? 0) + 1);
  }

  /** {@link Minted} */
  release(locals: Iterable<string>): void {
    for (const local of locals) {
      const held = (this.holders.get(local) ?? 0) - 1;
      if (held > 0) {
        this.holders.set(local, held);
        continue;
      }
      this.holders.delete(local);
      if (!this.pinned.has(local)) this.giveUp(local);
    }
  }

  /** {@link Minted} */
  delete(local: string): void {
    this.giveUp(local);
    this.pinned.delete(local);
  }

  /** {@link Minted} */
  clear(): void {
    for (const url of this.urls.values()) this.minted.delete(url);
    this.urls.clear();
    this.locals.clear();
    this.pinned.clear();
  }

  private giveUp(local: string): void {
    const url = this.urls.get(local);
    if (url !== undefined) {
      this.minted.delete(url);
      this.locals.delete(url);
    }
    this.urls.delete(local);
  }
}
