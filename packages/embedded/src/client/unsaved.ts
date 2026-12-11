import { EmbeddedUnsupportedError } from "../lib/error";
import type { Stranded } from "../../../../docs/spec/runtime/tabs.yaml";
import type { Unsaved } from "../../../../docs/spec/sync/status.yaml";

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

/** {@link Unsaved} {@link Stranded} */
export class UnsavedPrompt {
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
