/** Below this width the sidebar is a drawer over the canvas (arch/demo-workspace.md §8.4). */
const COMPACT = "(max-width: 767px)";

/** Whether the window is compact, as its media query answers now. */
export class Viewport {
  readonly #query = matchMedia(COMPACT);

  get compact(): boolean {
    return this.#query.matches;
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    this.#query.addEventListener("change", listener);
    return () => this.#query.removeEventListener("change", listener);
  };
}
