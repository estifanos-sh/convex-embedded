import { useColorScheme } from "react-native";

import { palettes, type Palette, type Scheme } from "../../lib/theme";

export { palettes, radius, space, type, type Palette } from "../../lib/theme";

/** The scheme the device shows: the demo follows the system's light or dark appearance. */
export function useScheme(): Scheme {
  return useColorScheme() === "dark" ? "dark" : "light";
}

export function usePalette(): Palette {
  return palettes[useScheme()];
}

export const mono = process.env.EXPO_OS === "ios" ? "Menlo" : "monospace";
