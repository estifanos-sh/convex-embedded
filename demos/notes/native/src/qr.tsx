import { create } from "qrcode";
import { useMemo } from "react";
import { StyleSheet, View } from "react-native";

import { palettes, radius, usePalette, useScheme, type Palette } from "./theme";

/** The quiet zone around the symbol, in modules; scanners read two reliably on a screen. */
const QUIET = 2;

/** One row's dark modules as runs: where each starts and how many it covers. */
function runs(text: string): {
  readonly size: number;
  readonly rows: readonly [number, number][][];
} {
  const { modules } = create(text, { errorCorrectionLevel: "M" });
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
 * `value` as a QR code on its own card, ink on the sheet surface in either scheme, drawn as runs of
 * modules so a code costs a view a run rather than one a module. The text it carries is the text
 * `keys.unlock` reads (docs/spec/sync/keys.yaml, Texts).
 */
export function Code({ value, size = 224 }: { value: string; size?: number }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const symbol = useMemo(() => runs(value), [value]);
  const module = size / (symbol.size + 2 * QUIET);
  return (
    <View
      accessibilityLabel="QR code"
      accessibilityRole="image"
      style={[styles.card, { width: size, height: size }]}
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
              backgroundColor: colors.content.primary,
            }}
          />
        )),
      )}
    </View>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    card: {
      backgroundColor: colors.background.secondary,
      borderRadius: radius.medium,
      borderCurve: "continuous",
      borderWidth: StyleSheet.hairlineWidth,
      borderColor: colors.line.whisper,
      overflow: "hidden",
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
