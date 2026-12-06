import { memo, type ReactElement } from "react";

import { geometry, Mark } from "../../lib/mark";

/** Below this many pixels a mark draws its small form: two rings, thicker strokes. */
const SMALL = 30;

/** One arc of a ring as an SVG path in the mark's 100x100 box. */
function arc(radius: number, start: number, sweep: number): string {
  const from = (start * Math.PI) / 180;
  const to = ((start + sweep) * Math.PI) / 180;
  const x = (angle: number): number => 50 + radius * Math.cos(angle);
  const y = (angle: number): number => 50 + radius * Math.sin(angle);
  return `M${x(from)} ${y(from)}A${radius} ${radius} 0 ${sweep > 180 ? 1 : 0} 1 ${x(to)} ${y(to)}`;
}

/**
 * A device's mark, drawn from its key (`keys.devices`' `device`, or the key a request text carries):
 * the same rings and hue on every screen and platform, so two screens can be compared by eye.
 * Nothing renders for a key the mark cannot read.
 */
export const DeviceMark = memo(function DeviceMark(props: {
  device: string;
  size: number;
  label?: string;
}): ReactElement | null {
  const size = props.size < SMALL ? "small" : "large";
  const mark = Mark.decode(props.device, size);
  if (mark === undefined) return null;
  const { radii, stroke, dot } = geometry[size];
  const color = `var(--device-${mark.hue})`;
  return (
    <svg
      className="mark"
      width={props.size}
      height={props.size}
      viewBox="0 0 100 100"
      role={props.label === undefined ? undefined : "img"}
      aria-label={props.label}
      aria-hidden={props.label === undefined ? true : undefined}
    >
      {mark.rings.map((ring, k) =>
        ring.map((each) => (
          <path
            key={`${k}:${each.start}`}
            d={arc(radii[k] ?? 0, each.start, each.sweep)}
            fill="none"
            stroke={color}
            strokeWidth={stroke}
            strokeLinecap="round"
            opacity={1 - k * 0.18}
          />
        )),
      )}
      <circle cx={50} cy={50} r={dot} fill={color} />
    </svg>
  );
});

/** A person: their initial on a disc of their hue, keyed by their user id. */
export function Person(props: {
  user: string;
  name: string;
  size?: 22 | 28 | 32 | 44;
}): ReactElement {
  const hue = Mark.decode(props.user, "small", "person")?.hue ?? 0;
  const size = props.size ?? 28;
  return (
    <span
      className="person"
      aria-hidden="true"
      style={{
        width: size,
        height: size,
        fontSize: Math.round(size * 0.44),
        background: `var(--device-${hue})`,
      }}
    >
      {(Array.from(props.name.trim())[0] ?? "?").toUpperCase()}
    </span>
  );
}
