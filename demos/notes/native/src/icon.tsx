import { SymbolView } from "expo-symbols";
import { View } from "react-native";

import { icons, type Drawn, type Glyph } from "../../lib/icons";
import { icon, ios } from "./theme";

/** The native screens' own meanings, beside the shared map: system chrome no other demo draws. */
const chrome = {
  menu: { sf: "line.3.horizontal", material: "menu" },
  share: { sf: "square.and.arrow.up", material: "ios_share" },
  faceId: { sf: "faceid", material: "fingerprint" },
  checklist: { sf: "checklist", material: "checklist" },
  camera: { sf: "camera", material: "photo_camera" },
  updown: { sf: "chevron.up.chevron.down", material: "arrow_drop_down" },
} as const satisfies Record<string, Glyph>;

const meanings = { ...icons, ...chrome };

export type Sense = keyof typeof meanings;

/**
 * One meaning of the icon map: its SF Symbol on iOS, or the dots drawn where SF Symbols has none,
 * and its Material Symbol (Rounded) on Android, at a size of `icon` and the weight of the text
 * beside it.
 */
export function Icon({
  name,
  size = icon.md,
  color,
  medium = false,
}: {
  name: Sense;
  size?: number;
  color: string;
  medium?: boolean;
}) {
  const glyph = meanings[name];
  if ("dots" in glyph)
    return ios ? (
      <Dots color={color} glyph={glyph} size={size} />
    ) : (
      <SymbolView name={{ android: glyph.material }} size={size} tintColor={color} />
    );
  return (
    <SymbolView
      name={{ ios: glyph.sf, android: glyph.material }}
      size={size}
      tintColor={color}
      weight={ios ? (medium ? "medium" : "regular") : undefined}
    />
  );
}

function Dots({ glyph, size, color }: { glyph: Drawn; size: number; color: string }) {
  const scale = size / 24;
  const width = 2 * glyph.radius * scale;
  return (
    <View style={{ width: size, height: size }}>
      {glyph.dots.map(([x, y]) => (
        <View
          key={`${x},${y}`}
          style={{
            position: "absolute",
            left: (x - glyph.radius) * scale,
            top: (y - glyph.radius) * scale,
            width,
            height: width,
            borderRadius: width / 2,
            backgroundColor: color,
          }}
        />
      ))}
    </View>
  );
}
