import { memo, type ReactElement } from "react";

import { Qr } from "../../lib/qr";
import { palettes } from "../../lib/theme";

/** The quiet zone every QR keeps around it, in modules. */
const QUIET = 4;

/**
 * A code drawn soft: round dots, finder patterns as rounded squares in the accent. It is always
 * dark on paper, in either scheme, since not every camera reads a code drawn light on dark.
 */
export const QrCode = memo(function QrCode(props: {
  text: string;
  size: number;
  label: string;
}): ReactElement {
  const qr = new Qr(props.text);
  const side = qr.size + QUIET * 2;
  const paper = palettes.light.background.secondary;
  const ink = palettes.light.content.primary;
  const accent = palettes.light.accent.pressed;
  const dots: ReactElement[] = [];
  for (let y = 0; y < qr.size; y++)
    for (let x = 0; x < qr.size; x++)
      if (qr.dark(x, y) && !qr.finder(x, y))
        dots.push(<circle key={`${x}.${y}`} cx={x + QUIET + 0.5} cy={y + QUIET + 0.5} r={0.42} />);
  const eyes = [
    [0, 0],
    [qr.size - 7, 0],
    [0, qr.size - 7],
  ];
  return (
    <svg
      className="qr"
      role="img"
      aria-label={props.label}
      width={props.size}
      height={props.size}
      viewBox={`0 0 ${side} ${side}`}
    >
      <rect width={side} height={side} rx={side * 0.06} fill={paper} />
      <g fill={ink}>{dots}</g>
      {eyes.map(([x = 0, y = 0]) => (
        <g key={`${x}.${y}`}>
          <rect
            x={x + QUIET + 0.5}
            y={y + QUIET + 0.5}
            width={6}
            height={6}
            rx={1.8}
            fill="none"
            stroke={accent}
            strokeWidth={1}
          />
          <rect x={x + QUIET + 2} y={y + QUIET + 2} width={3} height={3} rx={0.9} fill={accent} />
        </g>
      ))}
    </svg>
  );
});
