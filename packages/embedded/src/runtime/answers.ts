import {
  EmbeddedInvariantError,
  embeddedFailure,
  MutationRejectedError,
  type HostedSource,
} from "../lib/error";
import { Reader } from "../lib/reader";
import type { CoreAnswer } from "../storage/call";
import { CoreCalls } from "../storage/calls";
import type { Lease } from "./objects";
import type { Core } from "./core";

/** The path a file URL the core hands a handler names, which the host swaps for a local URL. */
const FILE = "/__convex_embedded/file/";

/** A value the core returned, with the ids of the files whose URLs it names. */
export class Decoded {
  constructor(
    readonly value: unknown,
    readonly files: ReadonlySet<string>,
  ) {}
}

/** What a call's answer is to the application that made it. */
export class Answers {
  constructor(private readonly core: Core) {}

  /** The value a call returned, or the error it ended with. */
  async value(answer: CoreAnswer, lease?: Lease, source?: HostedSource): Promise<unknown> {
    const { value, files } = Answers.plain(answer, source);
    return files.size === 0 ? value : await this.swapped(value, files, lease);
  }

  /**
   * The value a call returned before its file URLs are swapped, or the error it ended with; a
   * failure of the deployment's names `source` as Convex's client does.
   */
  static plain(answer: CoreAnswer, source?: HostedSource): Decoded {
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

  private static decode(bytes: Uint8Array): Decoded {
    const files = new Set<string>();
    const input = new Reader(bytes, (text) => {
      if (!text.startsWith("http")) return;
      const at = text.indexOf(FILE);
      if (at >= 0) files.add(text.slice(at + FILE.length));
    });
    const value = input.value();
    input.finish();
    return new Decoded(value, files);
  }

  /**
   * Every file URL the handler was handed is a local URL the host mints from the file's bytes,
   * held by `lease` when an evaluation reads it, all looked up in one read. Only the containers
   * on a path to a URL are copied.
   */
  async swapped(
    value: unknown,
    found: ReadonlySet<string>,
    lease: Lease | undefined,
  ): Promise<unknown> {
    const ids = [...found];
    const files = await this.core.store.file.readMany(ids);
    const minted = await Promise.all(
      ids.map(async (id, at) => {
        const metadata = files[at];
        if (metadata === undefined) {
          this.core.objects.delete(id);
          return null;
        }
        return (await this.core.objects.open(metadata, lease)) ?? null;
      }),
    );
    const urls = new Map(ids.map((id, at) => [id, minted[at]]));
    const swap = (held: unknown): unknown => {
      if (typeof held === "string") {
        if (!held.startsWith("http")) return held;
        const at = held.indexOf(FILE);
        return at >= 0 ? (urls.get(held.slice(at + FILE.length)) ?? null) : held;
      }
      if (Array.isArray(held)) {
        let copy: unknown[] | undefined;
        for (let index = 0; index < held.length; index++) {
          const child = swap(held[index]);
          if (child !== held[index]) (copy ??= held.slice())[index] = child;
        }
        return copy ?? held;
      }
      if (held !== null && typeof held === "object" && !(held instanceof ArrayBuffer)) {
        let copy: Record<string, unknown> | undefined;
        for (const [key, entry] of Object.entries(held)) {
          const child = swap(entry);
          if (child !== entry) (copy ??= { ...held })[key] = child;
        }
        return copy ?? held;
      }
      return held;
    };
    return swap(value);
  }
}
