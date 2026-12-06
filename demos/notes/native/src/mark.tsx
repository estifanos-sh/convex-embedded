import { useMemo } from "react";
import { StyleSheet, Text, View } from "react-native";

import { usePalette, type Palette } from "./theme";

import { geometry, Mark as Marks, type MarkValue } from "../../lib/mark";
import { hues } from "../../lib/theme";

/** Below this many points a mark draws its two-ring form (system.md, Device marks). */
const SMALL = 30;

/**
 * The spacing of a stroke's dots as a fraction of its width: overlapping round dots draw the
 * stroke and its round caps without a vector layer, and at a third of the width the scallops
 * along its edge stay under a tenth of a point at every size a screen draws.
 */
const STEP = 0.35;

interface Dot {
  readonly x: number;
  readonly y: number;
  readonly ring: number;
}

/** Every dot of `value`'s rings in its 100-point box, outermost ring first. */
function dots(value: MarkValue, small: boolean): readonly Dot[] {
  const { radii, stroke } = geometry[small ? "small" : "large"];
  const out: Dot[] = [];
  value.rings.forEach((arcs, ring) => {
    const radius = radii[ring] ?? 0;
    const step = ((STEP * stroke) / radius) * (180 / Math.PI);
    for (const { start, sweep } of arcs) {
      const count = Math.max(1, Math.ceil(sweep / step));
      for (let at = 0; at <= count; at++) {
        const angle = ((start + (sweep * at) / count) * Math.PI) / 180;
        out.push({ x: 50 + radius * Math.cos(angle), y: 50 + radius * Math.sin(angle), ring });
      }
    }
  });
  return out;
}

/** `color` at `alpha` over `surface`, both `#rrggbb`: a ring's opacity as a solid colour. */
function blend(color: string, surface: string, alpha: number): string {
  const channel = (hex: string, at: number) => parseInt(hex.slice(1 + 2 * at, 3 + 2 * at), 16);
  const mixed = [0, 1, 2].map((at) =>
    Math.round(channel(color, at) * alpha + channel(surface, at) * (1 - alpha))
      .toString(16)
      .padStart(2, "0"),
  );
  return `#${mixed.join("")}`;
}

/** A mark's hue in this scheme. */
export function hueOf(colors: Palette, hue: number): string {
  return colors.device[hues[hue] ?? "fuchsia"];
}

/**
 * A device's mark: rings of arcs in its hue, drawn from its key (`keys.devices`' `device`, or the
 * same key read from a request text), the same on every device so the approval step compares
 * them. A key the mark cannot read draws nothing. `surface` is what the mark stands on.
 */
export function DeviceMark({ of, size, surface }: { of: string; size: number; surface?: string }) {
  const colors = usePalette();
  const small = size < SMALL;
  const value = useMemo(() => Marks.decode(of, small ? "small" : "large", "device"), [of, small]);
  const points = useMemo(() => (value === undefined ? [] : dots(value, small)), [value, small]);
  if (value === undefined) return <View style={{ width: size, height: size }} />;
  const scale = size / 100;
  const { stroke, dot } = geometry[small ? "small" : "large"];
  const hue = hueOf(colors, value.hue);
  const under = surface ?? colors.background.secondary;
  const inks = value.rings.map((_, ring) => blend(hue, under, 1 - 0.18 * ring));
  const width = stroke * scale;
  return (
    <View
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={{ width: size, height: size }}
    >
      {points.map((point, at) => (
        <View
          key={at}
          style={{
            position: "absolute",
            left: point.x * scale - width / 2,
            top: point.y * scale - width / 2,
            width,
            height: width,
            borderRadius: width / 2,
            backgroundColor: inks[point.ring],
          }}
        />
      ))}
      <View
        style={{
          position: "absolute",
          left: (50 - dot) * scale,
          top: (50 - dot) * scale,
          width: 2 * dot * scale,
          height: 2 * dot * scale,
          borderRadius: dot * scale,
          backgroundColor: hue,
        }}
      />
    </View>
  );
}

/**
 * A person: their initial on a disc of their hue, keyed by their user id. Without an id (a
 * comment names its author only) the disc stays porcelain, never a guessed hue.
 */
export function Person({ name, user, size = 32 }: { name: string; user?: string; size?: number }) {
  const colors = usePalette();
  const value = user === undefined ? undefined : Marks.decode(user, "small", "person");
  const fill = value === undefined ? colors.background.primary : hueOf(colors, value.hue);
  return (
    <View
      style={[
        styles.person,
        { width: size, height: size, borderRadius: size / 2, backgroundColor: fill },
      ]}
    >
      <Text
        style={[
          styles.initial,
          {
            fontSize: size * 0.44,
            color: value === undefined ? colors.content.primary : colors.content.onAccent,
          },
        ]}
      >
        {(name.trim()[0] ?? "?").toUpperCase()}
      </Text>
    </View>
  );
}

const styles = StyleSheet.create({
  person: { alignItems: "center", justifyContent: "center" },
  initial: { fontWeight: "600" },
});
