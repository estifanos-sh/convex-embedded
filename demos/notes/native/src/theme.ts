import { StyleSheet, useColorScheme, useWindowDimensions, type TextStyle } from "react-native";

import {
  corner as corners,
  layout,
  palettes,
  type,
  type Palette,
  type Scheme,
} from "../../lib/theme";

export { icon, layout, palettes, space, type Palette } from "../../lib/theme";

export const ios = process.env.EXPO_OS === "ios";

/** The scheme the device shows: the demo follows the system's light or dark appearance. */
export function useScheme(): Scheme {
  return useColorScheme() === "dark" ? "dark" : "light";
}

export function usePalette(): Palette {
  return palettes[useScheme()];
}

/**
 * The platform's monospace, for the text a page's author marked as code and nothing else: the
 * interface itself sets no monospace.
 */
export const mono = ios ? "Menlo" : "monospace";

/** The smallest touch target the platform asks for. */
export const touch = ios ? layout.touchIos : layout.touchAndroid;

/** The least window width that is wide (iPad regular width, Android expanded at 840 dp). */
export const wideWidth = ios ? 700 : 840;

/** Whether the window is wide: the sidebar stands beside the page instead of a stack. */
export function useWide(): boolean {
  return useWindowDimensions().width >= wideWidth;
}

/** Corner radii by element, per platform (iOS's continuous corners, Material 3's shapes). */
export const corner = ios
  ? {
      sheet: corners.sheet.ios,
      group: corners.group.ios,
      button: corners.button.ios,
      field: corners.field.ios,
      card: corners.group.ios,
    }
  : { sheet: corners.sheet.android, group: 0, button: corners.button.android, field: 4, card: 16 };

const scale = type.scale;

/**
 * The platform's own type: SF Pro's text styles on iOS, the Material 3 scale in Roboto on Android.
 * No family is named, so each platform draws its system face.
 */
export const text = StyleSheet.create({
  large: ios
    ? {
        fontSize: scale.largeTitle.size,
        lineHeight: scale.largeTitle.line,
        fontWeight: "700",
        letterSpacing: scale.largeTitle.tracking,
      }
    : { fontSize: 32, lineHeight: 40, fontWeight: "400" },
  page: ios
    ? {
        fontSize: scale.pageTitle.size,
        lineHeight: scale.pageTitle.line,
        fontWeight: "700",
        letterSpacing: -0.4,
      }
    : { fontSize: 28, lineHeight: 36, fontWeight: "400" },
  title: ios
    ? {
        fontSize: scale.title.size,
        lineHeight: scale.title.line,
        fontWeight: "600",
        letterSpacing: -0.3,
      }
    : { fontSize: 24, lineHeight: 32, fontWeight: "400" },
  section: ios
    ? { fontSize: 20, lineHeight: 25, fontWeight: "600", letterSpacing: -0.2 }
    : { fontSize: 14, lineHeight: 20, fontWeight: "500", letterSpacing: 0.1 },
  heading: ios
    ? { fontSize: 20, lineHeight: 25, fontWeight: "600", letterSpacing: -0.2 }
    : { fontSize: 22, lineHeight: 28, fontWeight: "400" },
  body: ios
    ? { fontSize: 17, lineHeight: 22 }
    : { fontSize: 16, lineHeight: 24, letterSpacing: 0.15 },
  prose: ios
    ? { fontSize: scale.body.size, lineHeight: scale.body.line }
    : { fontSize: 16, lineHeight: 24, letterSpacing: 0.15 },
  subhead: ios
    ? { fontSize: scale.subhead.size, lineHeight: scale.subhead.line }
    : { fontSize: 14, lineHeight: 20, letterSpacing: 0.1 },
  footnote: ios
    ? { fontSize: scale.footnote.size, lineHeight: scale.footnote.line }
    : { fontSize: 12, lineHeight: 16, letterSpacing: 0.2 },
  button: ios
    ? { fontSize: 17, lineHeight: 22, fontWeight: "600" }
    : { fontSize: 14, lineHeight: 20, fontWeight: "500", letterSpacing: 0.1 },
} satisfies Record<string, TextStyle>);

/**
 * The page a screen stands on: iOS's grouped porcelain under inset groups of paper, Material's
 * paper under flat list items.
 */
export function ground(colors: Palette): string {
  return ios ? colors.background.primary : colors.background.secondary;
}

/**
 * A text field's caret, selection and handles, all in ink. iOS tints its own highlight from the
 * one colour; Android paints the highlight in it as given, so there it is ink at a tenth, under
 * text that stays readable, and the handles take full ink.
 */
export function caret(colors: Palette) {
  return {
    cursorColor: colors.content.primary,
    selectionColor: ios ? colors.content.primary : colors.background.selected,
    selectionHandleColor: colors.content.primary,
  } as const;
}
