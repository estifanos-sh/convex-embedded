import { EmbeddedUnsupportedError } from "../lib/error";
import type { Trace } from "../client/trace";
import type { Invited } from "../../../../docs/spec/sync/keys.yaml";

/**
 * The page's share of an invite link ({@link Invited}): the platform's share sheet where the
 * browser has one, else the clipboard, else `EMBEDDED_UNSUPPORTED` in the client's `keys.share`
 * span. The link is a secret, as the codes are: no span names it.
 */
export class Sheet {
  constructor(private readonly trace: Trace) {}

  present(link: string): Promise<void> {
    return this.trace.span("keys.share", {}, () => Sheet.#shared(link)).catch(() => undefined);
  }

  static async #shared(this: void, link: string): Promise<void> {
    if (typeof navigator.share === "function") {
      try {
        await navigator.share({ url: link });
        return;
      } catch (error) {
        // The person dismissed the sheet: the share was presented.
        if (error instanceof DOMException && error.name === "AbortError") return;
      }
    }
    const written =
      typeof navigator.clipboard?.writeText === "function" &&
      (await navigator.clipboard.writeText(link).then(
        () => true,
        () => false,
      ));
    if (written) return;
    throw new EmbeddedUnsupportedError(
      "this page can neither share an invite's link nor write it to the clipboard",
    );
  }
}
