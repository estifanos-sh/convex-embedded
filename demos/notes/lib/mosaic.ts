import type { Palette } from "./theme.ts";

/** One soft blob of the field: its centre in the unit square, its radius, and its color. */
interface Blob {
  readonly x: number;
  readonly y: number;
  readonly radius: number;
  readonly color: keyof Palette["mosaic"];
}

/**
 * The sign-in's mosaic (owner-approved 2026-12-12): a smooth warm field of the app icon's orange
 * with amber, gold and brick red, sampled one color per square tile. A client draws it as a tiny
 * image, one pixel a tile, scaled up without smoothing, with gutters in the page background over
 * it. Each blob drifts on its own slow ellipse; under Reduce Motion the field holds still at time
 * zero. `Mosaic.swift` and `Mosaic.kt` port this file.
 */
export class Mosaic {
  /** A tile's side on a phone and on a wide screen, in points. */
  static readonly tile = { phone: 22, wide: 30 } as const;
  /** The milliseconds between two repaints while the field drifts. */
  static readonly frame = 120;
  /** The narrowest screen that sets the form beside the mosaic, when it is wider than tall. */
  static readonly wide = 768;

  static readonly blobs: readonly Blob[] = [
    { x: 0.2, y: 0.15, radius: 0.3, color: "ember" },
    { x: 0.85, y: 0.2, radius: 0.28, color: "amber" },
    { x: 0.6, y: 0.45, radius: 0.22, color: "brick" },
    { x: 0.25, y: 0.7, radius: 0.26, color: "gold" },
    { x: 0.85, y: 0.85, radius: 0.3, color: "flame" },
    { x: 0.45, y: 0.95, radius: 0.24, color: "ochre" },
    { x: 0.05, y: 0.45, radius: 0.22, color: "sand" },
  ];

  /** A gutter's width beside tiles of `tile` points. */
  static gutter(this: void, tile: number): number {
    return Math.max(2, Math.round(tile / 16));
  }

  /** The field's `cols` by `rows` tiles at `time` milliseconds, as RGBA bytes row by row. */
  static paint(
    this: void,
    colors: Palette["mosaic"],
    cols: number,
    rows: number,
    time: number,
  ): Uint8ClampedArray<ArrayBuffer> {
    const rgb = Mosaic.blobs.map((blob) => {
      const hex = colors[blob.color];
      return [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16));
    });
    const centres = Mosaic.blobs.map((blob, at) => [
      blob.x + 0.08 * Math.sin(time * 0.00021 + at * 1.7),
      blob.y + 0.08 * Math.cos(time * 0.00017 + at * 2.3),
    ]);
    const out = new Uint8ClampedArray(cols * rows * 4);
    for (let y = 0; y < rows; y++)
      for (let x = 0; x < cols; x++) {
        const sum = [0, 0, 0];
        let total = 0;
        Mosaic.blobs.forEach((blob, at) => {
          const [cx = 0, cy = 0] = centres[at] ?? [];
          const d = Math.hypot((x + 0.5) / cols - cx, (y + 0.5) / rows - cy) / blob.radius;
          const weight = Math.exp(-d * d * 1.6) + 0.01;
          rgb[at]?.forEach((channel, c) => (sum[c] = (sum[c] ?? 0) + channel * weight));
          total += weight;
        });
        const k = (y * cols + x) * 4;
        out[k] = (sum[0] ?? 0) / total;
        out[k + 1] = (sum[1] ?? 0) / total;
        out[k + 2] = (sum[2] ?? 0) / total;
        out[k + 3] = 255;
      }
    return out;
  }
}
