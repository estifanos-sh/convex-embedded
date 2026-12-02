import { SymbolView } from "expo-symbols";

import { icons } from "../../lib/icons";
import { icon, ios } from "./theme";

export type Meaning = keyof typeof icons;

/**
 * One meaning of the shared icon map: its SF Symbol on iOS, its Material Symbol (Rounded) on
 * Android, at a size of `icon` and the weight of the text beside it.
 */
export function Icon({
  name,
  size = icon.md,
  color,
  medium = false,
}: {
  name: Meaning;
  size?: number;
  color: string;
  medium?: boolean;
}) {
  const glyph = icons[name];
  return (
    <SymbolView
      name={{ ios: glyph.sf, android: glyph.material }}
      size={size}
      tintColor={color}
      weight={ios ? (medium ? "medium" : "regular") : undefined}
    />
  );
}
