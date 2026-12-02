import type { ReactElement } from "react";

import { icons } from "../../lib/icons";

/** One meaning of the icon map, drawn from the self-hosted Material Symbols Rounded subset. */
export function Icon(props: {
  name: keyof typeof icons;
  size?: 16 | 18 | 20 | 24 | 32 | 48;
  /** Read aloud in place of the glyph; without one the glyph is decoration. */
  label?: string;
  className?: string;
}): ReactElement {
  const glyph = icons[props.name];
  const size = props.size ?? 18;
  return (
    <span
      className={props.className === undefined ? "icon" : `icon ${props.className}`}
      data-fill={"fill" in glyph ? "" : undefined}
      style={{ fontSize: size }}
      role={props.label === undefined ? undefined : "img"}
      aria-label={props.label}
      aria-hidden={props.label === undefined ? true : undefined}
    >
      {glyph.material}
    </span>
  );
}
