import { SymbolView } from "expo-symbols";

import { icons, type Glyph } from "../../lib/icons";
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

export type Meaning = keyof typeof meanings;

/**
 * One meaning of the icon map: its SF Symbol on iOS, its Material Symbol (Rounded) on Android, at
 * a size of `icon` and the weight of the text beside it.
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
  const glyph = meanings[name];
  return (
    <SymbolView
      name={{ ios: glyph.sf, android: glyph.material }}
      size={size}
      tintColor={color}
      weight={ios ? (medium ? "medium" : "regular") : undefined}
    />
  );
}
