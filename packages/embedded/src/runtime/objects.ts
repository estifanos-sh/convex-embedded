/**
 * The object URLs `getUrl` handed out, by the local file each names. A URL keeps its Blob, a
 * whole copy of the file, until it is revoked (File API, `URL.revokeObjectURL`), so one handed to
 * watches alone is revoked once no live watch's answer names it; one handed to a caller with no
 * lifetime (a one-off query, a mutation, an action) is kept until its file or partition goes.
 */
export class Objects {
  private readonly urls = new Map<string, string>();
  private readonly holders = new Map<string, number>();
  private readonly pinned = new Set<string>();

  get(local: string): string | undefined {
    return this.urls.get(local);
  }

  set(local: string, url: string): void {
    this.urls.set(local, url);
  }

  /** Keeps the URL of `local` for as long as the caller may hold it. */
  pin(local: string): void {
    this.pinned.add(local);
  }

  /** The watch answers that name each of `locals` now; the ones they replace follow, released. */
  hold(locals: Iterable<string>): void {
    for (const local of locals) this.holders.set(local, (this.holders.get(local) ?? 0) + 1);
  }

  release(locals: Iterable<string>): void {
    for (const local of locals) {
      const held = (this.holders.get(local) ?? 0) - 1;
      if (held > 0) {
        this.holders.set(local, held);
        continue;
      }
      this.holders.delete(local);
      if (!this.pinned.has(local)) this.delete(local);
    }
  }

  /** Revokes the URL of `local`, whoever holds it: its file is gone. */
  delete(local: string): void {
    const url = this.urls.get(local);
    if (url !== undefined && typeof URL.revokeObjectURL === "function") URL.revokeObjectURL(url);
    this.urls.delete(local);
    this.pinned.delete(local);
  }

  /** Revokes every URL: the partition they were handed out in was left. */
  clear(): void {
    if (typeof URL.revokeObjectURL === "function")
      for (const url of this.urls.values()) URL.revokeObjectURL(url);
    this.urls.clear();
    this.pinned.clear();
    this.holders.clear();
  }
}
