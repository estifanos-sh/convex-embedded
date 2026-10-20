import {
  EmbeddedInvariantError,
  embeddedFailure,
  MutationRejectedError,
  type HostedSource,
} from "../lib/error";
import { Reader } from "../lib/reader";
import type { CoreAnswer } from "../storage/call";
import { CoreCalls } from "../storage/calls";
import type { StoreBinding } from "../storage/binding";
import type { Lease } from "./objects";
import type { Core } from "./core";

/** The path a file URL the core hands a handler names, which the host swaps for a local URL. */
const FILE = "/__convex_embedded/file/";

/** What a call's answer is to the application that made it. */
export class Answers {
  constructor(private readonly core: Core) {}

  /** The value a call returned, or the error it ended with. */
  async value(answer: CoreAnswer, lease?: Lease, source?: HostedSource): Promise<unknown> {
    return await this.files(Answers.plain(answer, source), lease);
  }

  /**
   * The value a call returned before its file URLs are swapped, or the error it ended with; a
   * failure of the deployment's names `source` as Convex's client does.
   */
  static plain(answer: CoreAnswer, source?: HostedSource): unknown {
    switch (answer.kind) {
      case "returned":
        return Answers.decode(answer.value);
      case "threw":
        throw embeddedFailure(answer.failure, undefined, source);
      case "rejected":
        throw new MutationRejectedError(answer.mutationId, answer.error, answer.data);
      case "left":
        throw CoreCalls.left();
      case "failed":
        throw embeddedFailure(answer.failure);
      default:
        throw new EmbeddedInvariantError("the core answered another call");
    }
  }

  static decode(bytes: Uint8Array): unknown {
    const input = new Reader(bytes);
    const value = input.value();
    input.finish();
    return value;
  }

  /**
   * Every file URL the handler was handed is a local URL the host mints from the file's bytes,
   * held by `lease` when an evaluation reads it; a value that names none is answered as it is.
   */
  files(value: unknown, lease: Lease | undefined): unknown {
    const found = new Set<string>();
    const walk = (held: unknown): void => {
      if (typeof held === "string") {
        const at = held.indexOf(FILE);
        if (at >= 0 && held.startsWith("http")) found.add(held.slice(at + FILE.length));
      } else if (Array.isArray(held)) held.forEach(walk);
      else if (held !== null && typeof held === "object" && !(held instanceof ArrayBuffer))
        Object.values(held).forEach(walk);
    };
    walk(value);
    if (found.size === 0) return value;
    return this.swapped(value, found, lease);
  }

  private async swapped(
    value: unknown,
    found: ReadonlySet<string>,
    lease: Lease | undefined,
  ): Promise<unknown> {
    const { store } = this.core;
    const urls = new Map<string, string | null>();
    for (const id of found) urls.set(id, await this.url(store, id, lease));
    const swap = (held: unknown): unknown => {
      if (typeof held === "string") {
        const at = held.indexOf(FILE);
        if (at >= 0 && held.startsWith("http"))
          return urls.get(held.slice(at + FILE.length)) ?? null;
        return held;
      }
      if (Array.isArray(held)) return held.map(swap);
      if (held !== null && typeof held === "object" && !(held instanceof ArrayBuffer)) {
        return Object.fromEntries(Object.entries(held).map(([key, child]) => [key, swap(child)]));
      }
      return held;
    };
    return swap(value);
  }

  private async url(
    store: StoreBinding,
    id: string,
    lease: Lease | undefined,
  ): Promise<string | null> {
    const metadata = await store.file.read(id);
    if (metadata === undefined) {
      this.core.objects.delete(id);
      return null;
    }
    return (await this.core.objects.open(metadata, lease)) ?? null;
  }
}
