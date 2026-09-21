import { record, text } from "../lib/record";

const PATH = "/__convex_embedded/upload/";

/**
 * The token behind a local upload URL: minted by a mutation, carried below one path on the page's
 * own origin, and fulfilled by the client-side upload bridge instead of the network.
 */
export class UploadToken {
  /** @internal */
  static encode(token: string): string {
    return `${origin()}${PATH}${encodeURIComponent(token)}`;
  }

  /** The upload token when the request targets the embedded upload path. @internal */
  static decode(input: RequestInfo | URL): string | undefined {
    const url = typeof input === "string" || input instanceof URL ? input.toString() : input.url;
    let parsed: URL;
    try {
      parsed = new URL(url, origin());
    } catch {
      return undefined;
    }
    if (!parsed.pathname.startsWith(PATH)) return undefined;
    return decodeURIComponent(parsed.pathname.slice(PATH.length));
  }
}

// A page's own origin; a worker or Node has no location and gets a placeholder host.
function origin(): string {
  return text(record(record(globalThis)?.location)?.origin) ?? "http://convex-embedded.local";
}
