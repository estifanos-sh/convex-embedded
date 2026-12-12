import type { Members } from "../../../../docs/spec/sync/peers.yaml";

/** {@link Members} */
export class Relays {
  static decode(this: void, text: string | undefined): string[] | undefined {
    const urls = (text ?? "")
      .split(",")
      .map((entry) => entry.trim())
      .filter((entry) => entry !== "");
    for (const url of urls) if (!/^https?:$/.test(URL.parse(url)?.protocol ?? "")) return undefined;
    return urls;
  }
}
