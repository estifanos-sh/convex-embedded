import { record, text } from "../lib/record";
import type { Uploaded } from "../../../../docs/spec/runtime/client.yaml";

const PATH = "/__convex_embedded/upload/";

/** {@link Uploaded} */
export class UploadToken {
  /** {@link Uploaded} */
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

// docs/spec/runtime/client.yaml, Uploaded
function origin(): string {
  return text(record(record(globalThis)?.location)?.origin) ?? "http://convex-embedded.local";
}
