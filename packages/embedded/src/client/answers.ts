import { EmbeddedInvariantError, embeddedFailure, type HostedSource } from "../lib/error";
import type { Spot } from "../lib/reader";
import type { CoreAnswer, WatchEdit } from "../storage/call";
import { CoreCalls } from "../storage/calls";
import { Decoded } from "./decoded";
import type { WatchEdit as PatchEdit, WatchPatch } from "./patch";
import type { Core } from "./core";
import type { Minted } from "../../../../docs/spec/runtime/client.yaml";

/** {@link Minted} */
const FILE = "/__convex_embedded/file/";

/** {@link Minted} */
export class Answers {
  constructor(private readonly core: Core) {}

  /** {@link Minted} */
  async value(answer: CoreAnswer, source?: HostedSource): Promise<unknown> {
    const decoded = this.plain(answer, source);
    return decoded.spots.length === 0 ? decoded.value : await this.swapped(decoded, true);
  }

  /** {@link Minted} */
  plain(answer: CoreAnswer, source?: HostedSource): Decoded {
    switch (answer.kind) {
      case "returned":
        return this.core.store.decoder.value(answer.value, FILE);
      case "threw":
        throw embeddedFailure(answer.failure, undefined, source);
      case "left":
        throw CoreCalls.left();
      case "failed":
        throw embeddedFailure(answer.failure);
      default:
        throw new EmbeddedInvariantError("the core answered another call");
    }
  }

  edited(
    edits: readonly WatchEdit[],
    bytes: Uint8Array | undefined,
  ): { decoded: Decoded; patch: WatchPatch } {
    if (bytes === undefined) throw Answers.unlanded();
    const { value: puts, spots } = this.core.store.decoder.value(bytes, FILE);
    if (!Array.isArray(puts)) throw Answers.unlanded();
    const placed: Array<{ holder: unknown[] | Record<string, unknown>; key: number | string }> = [];
    let next = 0;
    const take = (count: number): unknown[] => {
      if (next + count > puts.length) throw Answers.unlanded();
      next += count;
      return puts.slice(next - count, next);
    };
    const patch: WatchPatch = {
      edits: edits.map((edit): PatchEdit => {
        switch (edit.kind) {
          case "set": {
            const put = { path: edit.path, value: take(1)[0] };
            placed.push({ holder: put, key: "value" });
            return put;
          }
          case "remove":
            return { path: edit.path, remove: true };
          case "splice": {
            const insert = take(edit.put);
            for (let at = 0; at < insert.length; at++) placed.push({ holder: insert, key: at });
            return { at: edit.at, cut: edit.cut, insert, path: edit.path };
          }
          case "text":
            return { at: edit.at, cut: edit.cut, insert: edit.put, path: edit.path };
        }
      }),
    };
    for (const spot of spots)
      if (spot.holder === puts && typeof spot.key === "number")
        Object.assign(spot, placed[spot.key]);
    return { decoded: new Decoded(patch, spots), patch };
  }

  private static unlanded(): EmbeddedInvariantError {
    return new EmbeddedInvariantError(
      "the core's watch edits put more than their publication carries",
    );
  }

  static file(this: void, spot: Spot): string {
    return spot.text.slice(spot.text.indexOf(FILE) + FILE.length);
  }

  /** {@link Minted} */
  async swapped({ value, spots }: Decoded, pinned: boolean): Promise<unknown> {
    const ids = [...new Set(spots.map(Answers.file))];
    const files = await this.core.store.file.readMany(ids);
    const minted = await Promise.all(
      ids.map(async (id, at) => {
        const metadata = files[at];
        if (metadata === undefined) {
          this.core.objects.delete(id);
          return null;
        }
        return (await this.core.objects.open(metadata, pinned)) ?? null;
      }),
    );
    const urls = new Map(ids.map((id, at) => [id, minted[at] ?? null]));
    let root = value;
    for (const spot of spots) {
      const url = urls.get(Answers.file(spot)) ?? null;
      if (spot.holder === undefined) root = url;
      else Reflect.set(spot.holder, spot.key, url);
    }
    return root;
  }
}
