import type { Members } from "../../../../docs/spec/sync/peers.yaml";

/** The relays of the deployment's `CONVEX_EMBEDDED_RELAYS`, which it hands its devices ({@link Members}). */
export class Relays {
  /**
   * The http or https URLs of a comma-separated list, none for an unset or blank variable;
   * `undefined` when an entry is none.
   */
  static decode(this: void, text: string | undefined): string[] | undefined {
    const urls = (text ?? "")
      .split(",")
      .map((entry) => entry.trim())
      .filter((entry) => entry !== "");
    for (const url of urls) if (!/^https?:$/.test(URL.parse(url)?.protocol ?? "")) return undefined;
    return urls;
  }
}
