import { useEffect, useMemo, useState } from "react";
import { AccessibilityInfo, StyleSheet, View, type LayoutChangeEvent } from "react-native";

import { usePalette } from "./theme";

import { Mosaic as Field } from "../../lib/mosaic";

/**
 * The sign-in's mosaic (`demos/notes/lib/mosaic.ts`): a warm field of the app icon's colors in
 * square tiles of about `tile` points, one view a tile with the page background showing between
 * them as the gutters, drifting slowly and still under Reduce Motion.
 */
export function Mosaic({ tile, radius }: { tile: number; radius: number }) {
  const colors = usePalette();
  const [size, setSize] = useState<{ width: number; height: number } | null>(null);
  const [still, setStill] = useState(true);
  const [time, setTime] = useState(0);
  useEffect(() => {
    void AccessibilityInfo.isReduceMotionEnabled().then(setStill);
    const subscription = AccessibilityInfo.addEventListener("reduceMotionChanged", setStill);
    return () => subscription.remove();
  }, []);
  useEffect(() => {
    if (still) return;
    let request = 0;
    let painted = -Infinity;
    const tick = (now: number) => {
      if (now - painted >= Field.frame) {
        painted = now;
        setTime(now);
      }
      request = requestAnimationFrame(tick);
    };
    request = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(request);
  }, [still]);
  const cols = size === null ? 0 : Math.max(1, Math.round(size.width / tile));
  const rows = size === null ? 0 : Math.max(1, Math.round(size.height / tile));
  const bytes = useMemo(
    () => Field.paint(colors.mosaic, cols, rows, still ? 0 : time),
    [colors.mosaic, cols, rows, still, time],
  );
  const gutter = Field.gutter(tile);
  const onLayout = ({ nativeEvent }: LayoutChangeEvent) => setSize(nativeEvent.layout);
  return (
    <View
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      onLayout={onLayout}
      style={[styles.frame, { borderRadius: radius, gap: gutter }]}
    >
      {size === null
        ? null
        : Array.from({ length: rows }, (_, row) => (
            <View key={row} style={[styles.row, { gap: gutter }]}>
              {Array.from({ length: cols }, (_, col) => {
                const k = (row * cols + col) * 4;
                const fill = `rgb(${bytes[k]}, ${bytes[k + 1]}, ${bytes[k + 2]})`;
                return <View key={col} style={[styles.tile, { backgroundColor: fill }]} />;
              })}
            </View>
          ))}
    </View>
  );
}

const styles = StyleSheet.create({
  frame: { flex: 1, overflow: "hidden", borderCurve: "continuous" },
  row: { flex: 1, flexDirection: "row" },
  tile: { flex: 1 },
});
