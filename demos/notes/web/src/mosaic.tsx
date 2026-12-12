import { useEffect, useRef, type ReactElement } from "react";

import { cn } from "@/lib/utils";

import { Mosaic as Field } from "../../lib/mosaic";
import { palettes } from "../../lib/theme";

const DARK = "(prefers-color-scheme: dark)";
const STILL = "(prefers-reduced-motion: reduce)";
/** The screens that set the form beside the mosaic, as the sign-in's layout does. */
export const WIDE = `(min-width: ${Field.wide}px) and (orientation: landscape)`;

/**
 * The drawing of one mosaic: its canvas holds one pixel a tile, the browser scales it up without
 * smoothing to fill the frame in whole tiles, and the gutters are a repeating gradient over it in
 * the page background. It repaints every `Field.frame` milliseconds while the field drifts, and
 * once on a resize or a change of scheme or of Reduce Motion.
 */
class Painter {
  readonly #frame: HTMLDivElement;
  readonly #canvas: HTMLCanvasElement;
  readonly #gutters: HTMLDivElement;
  readonly #wide = matchMedia(WIDE);
  readonly #dark = matchMedia(DARK);
  readonly #still = matchMedia(STILL);
  readonly #resize: ResizeObserver;
  #request = 0;
  #painted = -Infinity;

  constructor(frame: HTMLDivElement, canvas: HTMLCanvasElement, gutters: HTMLDivElement) {
    this.#frame = frame;
    this.#canvas = canvas;
    this.#gutters = gutters;
    this.#resize = new ResizeObserver(this.#restart);
    this.#resize.observe(frame);
    for (const query of [this.#wide, this.#dark, this.#still])
      query.addEventListener("change", this.#restart);
  }

  close(): void {
    cancelAnimationFrame(this.#request);
    this.#resize.disconnect();
    for (const query of [this.#wide, this.#dark, this.#still])
      query.removeEventListener("change", this.#restart);
  }

  get #tile(): number {
    return this.#wide.matches ? Field.tile.wide : Field.tile.phone;
  }

  readonly #restart = (): void => {
    cancelAnimationFrame(this.#request);
    this.#painted = -Infinity;
    this.#request = requestAnimationFrame(this.#tick);
  };

  readonly #tick = (time: number): void => {
    const still = this.#still.matches;
    if (time - this.#painted >= Field.frame) {
      this.#paint(still ? 0 : time);
      this.#painted = time;
    }
    if (!still) this.#request = requestAnimationFrame(this.#tick);
  };

  #paint(time: number): void {
    const { width, height } = this.#frame.getBoundingClientRect();
    const cols = Math.max(1, Math.round(width / this.#tile));
    const rows = Math.max(1, Math.round(height / this.#tile));
    const context = this.#canvas.getContext("2d");
    if (context === null) return;
    this.#canvas.width = cols;
    this.#canvas.height = rows;
    const colors = palettes[this.#dark.matches ? "dark" : "light"].mosaic;
    context.putImageData(new ImageData(Field.paint(colors, cols, rows, time), cols, rows), 0, 0);
    const gutter = Field.gutter(this.#tile);
    const style = this.#gutters.style;
    style.backgroundImage = [
      `linear-gradient(to right, var(--background) ${gutter}px, transparent ${gutter}px)`,
      `linear-gradient(to bottom, var(--background) ${gutter}px, transparent ${gutter}px)`,
    ].join(", ");
    style.backgroundSize = `${width / cols}px ${height / rows}px`;
    style.backgroundPosition = `${-gutter / 2}px ${-gutter / 2}px`;
  }
}

/**
 * The sign-in's mosaic (`demos/notes/lib/mosaic.ts`): a warm field of the app icon's colors in
 * square tiles, drifting slowly, still under Reduce Motion.
 */
export function Mosaic(props: { className?: string }): ReactElement {
  const frame = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const gutters = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (frame.current === null || canvas.current === null || gutters.current === null) return;
    const painter = new Painter(frame.current, canvas.current, gutters.current);
    return () => painter.close();
  }, []);
  return (
    <div ref={frame} aria-hidden className={cn("relative overflow-hidden", props.className)}>
      <canvas ref={canvas} className="absolute inset-0 size-full [image-rendering:pixelated]" />
      <div ref={gutters} className="absolute inset-0" />
    </div>
  );
}
