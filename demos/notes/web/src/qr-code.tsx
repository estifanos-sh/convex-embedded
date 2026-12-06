import { memo, type ReactElement } from "react";

import { Qr } from "../../lib/qr";
import { palettes } from "../../lib/theme";
import { DeviceMark } from "./mark";

/** The quiet zone every QR keeps around it, in modules. */
const QUIET = 4;

/** The share of the code's width the centred mark clears; level H restores up to 30% of a code. */
const HOLE = 0.26;

/**
 * A code drawn soft: round dots, finder patterns as rounded squares. It is always ink on paper, in
 * either scheme, since not every camera reads a code drawn light on dark. With `mark`, the device's
 * mark sits in its middle, over modules the high error-correction level restores.
 */
export const QrCode = memo(function QrCode(props: {
  text: string;
  size: number;
  label: string;
  mark?: string;
}): ReactElement {
  const qr = new Qr(props.text, props.mark === undefined ? "medium" : "high");
  const side = qr.size + QUIET * 2;
  const paper = palettes.light.background.secondary;
  const ink = palettes.light.content.primary;
  const centre = side / 2;
  const hole = props.mark === undefined ? 0 : (qr.size * HOLE) / 2;
  const dots: ReactElement[] = [];
  for (let y = 0; y < qr.size; y++)
    for (let x = 0; x < qr.size; x++) {
      const cx = x + QUIET + 0.5;
      const cy = y + QUIET + 0.5;
      if (Math.hypot(cx - centre, cy - centre) < hole + 0.5) continue;
      if (qr.dark(x, y) && !qr.finder(x, y))
        dots.push(<circle key={`${x}.${y}`} cx={cx} cy={cy} r={0.42} />);
    }
  const eyes = [
    [0, 0],
    [qr.size - 7, 0],
    [0, qr.size - 7],
  ];
  return (
    <div className="qr" style={{ width: props.size, height: props.size }}>
      <svg
        role="img"
        aria-label={props.label}
        width={props.size}
        height={props.size}
        viewBox={`0 0 ${side} ${side}`}
      >
        <rect width={side} height={side} rx={side * 0.04} fill={paper} />
        <g fill={ink}>{dots}</g>
        {eyes.map(([x = 0, y = 0]) => (
          <g key={`${x}.${y}`}>
            <rect
              x={x + QUIET + 0.5}
              y={y + QUIET + 0.5}
              width={6}
              height={6}
              rx={1.6}
              fill="none"
              stroke={ink}
              strokeWidth={1}
            />
            <rect x={x + QUIET + 2} y={y + QUIET + 2} width={3} height={3} rx={0.8} fill={ink} />
          </g>
        ))}
      </svg>
      {props.mark === undefined ? null : (
        <span className="qrMark">
          <DeviceMark
            device={props.mark}
            size={Math.round((props.size * HOLE * qr.size * 0.8) / side)}
          />
        </span>
      )}
    </div>
  );
});
