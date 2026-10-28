import type { DocumentSaveState } from "./status";

/**
 * The title's save state, which only the bar's pill reads, so a save settling re-renders the
 * pill and not the screen.
 */
export class Saving {
  #state: DocumentSaveState = "saved";
  readonly #listeners = new Set<() => void>();

  readonly read = (): DocumentSaveState => this.#state;

  readonly subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  };

  set(state: DocumentSaveState): void {
    if (state === this.#state) return;
    this.#state = state;
    for (const listener of this.#listeners) listener();
  }
}
