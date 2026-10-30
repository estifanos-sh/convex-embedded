import {
  EmbeddedInvariantError,
  embeddedFailure,
  MutationRejectedError,
  type HostedSource,
} from "../lib/error";
import { Reader, type Spot } from "../lib/reader";
import type { CoreAnswer, WatchEdit } from "../storage/call";
import { CoreCalls } from "../storage/calls";
import type { Lease } from "./objects";
import type { Core } from "./core";

/** The path a file URL the core hands a handler names, which the host swaps for a local URL. */
const FILE = "/__convex_embedded/file/";

/** A value the core returned, with where each file URL it names stands in it. */
export class Decoded {
  constructor(
    readonly value: unknown,
    readonly spots: readonly Spot[],
  ) {}
}

/** What a call's answer is to the application that made it. */
export class Answers {
  constructor(private readonly core: Core) {}

  /** The value a call returned, or the error it ended with. */
  async value(answer: CoreAnswer, lease?: Lease, source?: HostedSource): Promise<unknown> {
    const decoded = Answers.plain(answer, source);
    return decoded.spots.length === 0 ? decoded.value : await this.swapped(decoded, lease);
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
    const input = new Reader(bytes, Answers.named);
    const value = input.value();
    input.finish();
    return new Decoded(value, input.spots);
  }

  static edited(bytes: Uint8Array, edits: readonly WatchEdit[]): Decoded {
    const payloads: unknown[] = [];
    const spots: Spot[] = [];
    for (const edit of edits) {
      if (edit.kind === "remove") {
        payloads.push(undefined);
        continue;
      }
      const input = new Reader(bytes, Answers.named);
      input.seek(edit.path);
      payloads.push(edit.kind === "set" ? input.value() : input.window(edit.at, edit.put));
      for (const spot of input.spots) {
        if (spot.holder === undefined) {
          spot.holder = payloads;
          spot.key = payloads.length - 1;
        }
        spots.push(spot);
      }
    }
    return new Decoded(payloads, spots);
  }

  private static named(this: void, text: string): boolean {
    return text.startsWith("http") && text.includes(FILE);
  }

  static file(this: void, spot: Spot): string {
    return spot.text.slice(spot.text.indexOf(FILE) + FILE.length);
  }

  /**
   * Every file URL the handler was handed is a local URL the host mints from the file's bytes,
   * held by `lease` when an evaluation reads it, all looked up in one read. The decoded value is
   * the answer's own, which nothing else holds, so each URL is set where it stands: the swap costs
   * the files the answer names, not the answer.
   */
  async swapped({ value, spots }: Decoded, lease: Lease | undefined): Promise<unknown> {
    const ids = [...new Set(spots.map(Answers.file))];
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
