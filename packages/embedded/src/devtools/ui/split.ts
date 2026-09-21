/// <reference lib="dom" />

import { Signal } from "../../lib/signal";
import { el } from "./dom";

export interface SplitOptions {
  /** localStorage key the width persists under. */
  key: string;
  label: string;
  fallback: number;
  min: number;
  max: number;
  /** Whether dragging the handle leftwards grows the pane, as for a pane on the right. */
  invert?: boolean;
}

/** One resizable pane width: persisted, bounded, and dragged through `handle`. */
export class Split {
  readonly width: Signal<number>;
  readonly handle: HTMLButtonElement;

  constructor(private readonly options: SplitOptions) {
    const stored = Number(localStorage.getItem(options.key));
    this.width = new Signal(Number.isFinite(stored) && stored > 0 ? stored : options.fallback);
    this.handle = el("button", {
      className: "ce-split-handle",
      on: {
        dblclick: () => this.write(options.fallback),
        pointerdown: (event) => this.drag(event),
      },
    });
    this.handle.type = "button";
    this.handle.ariaLabel = options.label;
    this.handle.title = `${options.label}. Drag to resize. Double-click to reset.`;
  }

  /** The width that fits a container allowing at most `limit`; a clamped width is written back. */
  fit(limit: number): number {
    const { min, max } = this.options;
    const next = clamp(this.width.get(), min, Math.min(max, Math.max(min, limit)));
    if (next !== this.width.get()) this.width.write(next);
    return next;
  }

  private write(value: number): void {
    this.width.write(value);
    localStorage.setItem(this.options.key, String(Math.round(value)));
  }

  private drag(event: Event): void {
    const { handle, options } = this;
    if (!(event instanceof PointerEvent)) return;
    event.preventDefault();
    handle.setPointerCapture(event.pointerId);
    const startX = event.clientX;
    const start = this.width.get();
    document.body.classList.add("ce-resizing");
    document.body.style.cursor = "col-resize";

    const move = (next: PointerEvent) => {
      const delta = next.clientX - startX;
      this.write(clamp(start + (options.invert ? -delta : delta), options.min, options.max));
    };
    const stop = (next: PointerEvent) => {
      handle.releasePointerCapture(next.pointerId);
      document.body.classList.remove("ce-resizing");
      document.body.style.cursor = "";
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", stop);
      handle.removeEventListener("pointercancel", stop);
    };

    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", stop);
    handle.addEventListener("pointercancel", stop);
  }
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}
