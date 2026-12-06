import { create } from "qrcode";
import { useMemo, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";

import { palettes } from "./theme";

/** The quiet zone around the symbol, in modules; scanners read two reliably on a screen. */
const QUIET = 2;

/** One row's dark modules as runs: where each starts and how many it covers. */
function runs(
  text: string,
  level: "M" | "H",
): {
  readonly size: number;
  readonly rows: readonly [number, number][][];
} {
  const { modules } = create(text, { errorCorrectionLevel: level });
  const rows: [number, number][][] = [];
  for (let row = 0; row < modules.size; row++) {
    const line: [number, number][] = [];
    let start = -1;
    for (let column = 0; column <= modules.size; column++) {
      const dark = column < modules.size && modules.get(row, column) === 1;
      if (dark && start < 0) start = column;
      if (!dark && start >= 0) {
        line.push([start, column - start]);
        start = -1;
      }
    }
    rows.push(line);
  }
  return { size: modules.size, rows };
}

/**
 * `value` as a QR code, ink on paper in either scheme since scanners read dark modules on a light
 * ground, drawn as runs of modules so a code costs a view a run rather than one a module. The text
 * is what `keys.unlock` reads (docs/spec/sync/keys.yaml, Texts). `children` sit at its centre on a
 * paper disc; the code then carries the high error correction that reads through them.
 */
export function Code({
  value,
  size = 264,
  children,
}: {
  value: string;
  size?: number;
  children?: ReactNode;
}) {
  const centred = children !== undefined;
  const symbol = useMemo(() => runs(value, centred ? "H" : "M"), [value, centred]);
  const module = size / (symbol.size + 2 * QUIET);
  const { content, background } = palettes.light;
  return (
    <View
      accessibilityLabel="QR code"
      accessibilityRole="image"
      style={[styles.card, { width: size, height: size, backgroundColor: background.secondary }]}
    >
      {symbol.rows.map((line, row) =>
        line.map(([start, length]) => (
          <View
            key={`${row}:${start}`}
            style={{
              position: "absolute",
              top: (row + QUIET) * module,
              left: (start + QUIET) * module,
              width: length * module + 0.5,
              height: module + 0.5,
              backgroundColor: content.primary,
            }}
          />
        )),
      )}
      {centred ? (
        <View style={[StyleSheet.absoluteFill, styles.centre]}>
          <View style={[styles.disc, { backgroundColor: background.secondary }]}>{children}</View>
        </View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  card: { overflow: "hidden", borderRadius: 12, borderCurve: "continuous" },
  centre: { alignItems: "center", justifyContent: "center" },
  disc: { padding: 6, borderRadius: 999 },
});
