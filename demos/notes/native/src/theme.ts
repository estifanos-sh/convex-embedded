import { useColorScheme, useWindowDimensions } from "react-native";

import { layout, palettes, type, type Palette, type Scheme } from "../../lib/theme";

export { icon, layout, palettes, radius, space, type, type Palette } from "../../lib/theme";

export const ios = process.env.EXPO_OS === "ios";

/** The scheme the device shows: the demo follows the system's light or dark appearance. */
export function useScheme(): Scheme {
  return useColorScheme() === "dark" ? "dark" : "light";
}

export function usePalette(): Palette {
  return palettes[useScheme()];
}

export const mono = ios ? type.mono.ios : type.mono.android;

/** The smallest touch target the platform asks for. */
export const touch = ios ? layout.touchIos : layout.touchAndroid;

/**
 * Whether the window is wide (iPad regular width, Android expanded at 840 dp): the sidebar stands
 * beside the page instead of a stack.
 */
export function useWide(): boolean {
  return useWindowDimensions().width >= (ios ? 700 : 840);
}
