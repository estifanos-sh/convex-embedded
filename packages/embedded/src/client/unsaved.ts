import { EmbeddedUnsupportedError } from "../lib/error";
import type { Stranded } from "../../../../docs/spec/runtime/tabs.yaml";

interface UnloadEvent {
  preventDefault(): void;
  returnValue: unknown;
}

interface Page {
  addEventListener(type: "beforeunload", listener: (event: UnloadEvent) => void): void;
  removeEventListener(type: "beforeunload", listener: (event: UnloadEvent) => void): void;
}

interface Scope {
  readonly window?: Partial<Page>;
  readonly globalThis: unknown;
}

const CONFIRMATION = "Are you sure you want to leave? Your changes may not be saved.";

/**
 * Convex's `unsavedChangesWarning` (convex-js `browser/sync/client.ts`): on by default where the
 * page has a `window`, it asks the browser to confirm leaving while `unsaved` says a mutation has no
 * answer, or one the device committed has not settled with the deployment ({@link Stranded}).
 */
export class UnsavedWarning {
  private readonly page: Partial<Page> | undefined;

  constructor(
    option: boolean | undefined,
    private readonly unsaved: () => boolean,
  ) {
    const scope: Scope = globalThis;
    const page = scope.window;
    if (page?.addEventListener === undefined || page.removeEventListener === undefined) {
      if (option === true)
        throw new EmbeddedUnsupportedError(
          "unsavedChangesWarning requested, but window.addEventListener not found! Remove {unsavedChangesWarning: true} from Convex client options.",
        );
      return;
    }
    if (option === false) return;
    this.page = page;
    page.addEventListener("beforeunload", this.warn);
  }

  close(): void {
    this.page?.removeEventListener?.("beforeunload", this.warn);
  }

  private readonly warn = (event: UnloadEvent): string | undefined => {
    if (!this.unsaved()) return undefined;
    event.preventDefault();
    event.returnValue = CONFIRMATION;
    return CONFIRMATION;
  };
}
