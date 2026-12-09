import type { BlobUrlSurface, FileMetadata } from "../storage/types";
import type { Urls } from "../../../../docs/spec/queries/watches.yaml";

/**
 * The local URLs `getUrl` handed out, by the local file each names. A URL keeps a whole copy of
 * the file (an object URL its Blob, a mobile one its file) until it is given up. A URL a watch's
 * answer names is held while the core holds it ({@link Urls}); one handed to a caller with no
 * lifetime (a one-off query, a mutation, an action) is kept until its file or partition goes. The
 * URL itself is minted and given up by the host's port (`BlobUrlSurface`).
 */
export class Objects {
  private readonly urls = new Map<string, string>();
  private readonly locals = new Map<string, string>();
  private readonly minting = new Map<string, Promise<string | undefined>>();
  private readonly holders = new Map<string, number>();
  private readonly pinned = new Set<string>();

  constructor(private readonly minted: BlobUrlSurface) {}

  /**
   * The URL of the stored `file`, minted once however many callers ask at once, kept for good
   * when `pinned`, else while the core holds it. `undefined` when the store holds no bytes or the
   * host has no local URL to give.
   */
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
        // Every holder let go, or the file went, while it was minted: no one would give it up.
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

  /** Counts one more holder of each of `locals`. */
  hold(locals: Iterable<string>): void {
    for (const local of locals) this.holders.set(local, (this.holders.get(local) ?? 0) + 1);
  }

  /** Counts one holder fewer of each of `locals`, giving up each URL no holder or pin keeps. */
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

  /** Gives up the URL of `local`, whoever holds it: its file is gone. */
  delete(local: string): void {
    this.giveUp(local);
    this.pinned.delete(local);
  }

  /**
   * Gives up every URL: the partition they were handed out in was left. The core's holds stay,
   * so a held file's URL is minted again when an answer names it.
   */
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
