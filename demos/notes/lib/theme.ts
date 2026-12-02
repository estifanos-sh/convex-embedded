/**
 * The notes demos' one theme, estifanos.sh's palette and type. Light is the docs site's paper,
 * sheet and inks. Dark is the site's own dark surfaces (masthead, footer, code windows): broadcast
 * ink under studio sheet at the alphas those rules use (0.08 raised, 0.13 hover, 0.45 quiet, 0.7
 * caption). A signal that does not read on a scheme's page moves toward that scheme's ink: dark
 * lifts it 40% toward studio sheet, light deepens the stripe yellow 45% toward broadcast ink. The
 * editor's color marks are BlockNote's own light and dark sets.
 *
 * The Expo demo imports this file; `demos/notes/lib/theme.write.ts` writes it out for the others
 * as `demos/notes/web/src/theme.css`, `demos/notes/swift/Notes/Theme.swift` and
 * `demos/notes/android/src/main/kotlin/dev/convex/embedded/notes/Theme.kt`.
 */
export interface Palette {
  readonly background: {
    readonly primary: string;
    readonly secondary: string;
    readonly tertiary: string;
    readonly inset: string;
    readonly hover: string;
    readonly selected: string;
    readonly error: string;
    readonly success: string;
  };
  readonly content: {
    readonly primary: string;
    readonly secondary: string;
    readonly tertiary: string;
    readonly accent: string;
    readonly error: string;
    readonly success: string;
    readonly onAccent: string;
  };
  readonly line: { readonly whisper: string; readonly standard: string; readonly emphasis: string };
  readonly accent: { readonly base: string; readonly pressed: string };
  readonly selection: { readonly background: string; readonly content: string };
  readonly status: {
    readonly synced: string;
    readonly syncing: string;
    readonly offline: string;
    readonly rejected: string;
    readonly peer: string;
    readonly sealed: string;
  };
  readonly stripe: { readonly yellow: string; readonly red: string; readonly plum: string };
  /** A run's text color mark, by BlockNote's color names. */
  readonly mark: Readonly<Record<Color, string>>;
  /** A run's background color mark. */
  readonly wash: Readonly<Record<Color, string>>;
}

/** BlockNote's color names, which a run's `textColor` and `backgroundColor` marks carry. */
export type Color =
  | "gray"
  | "brown"
  | "red"
  | "orange"
  | "yellow"
  | "green"
  | "blue"
  | "purple"
  | "pink";

export type Scheme = "light" | "dark";

export const palettes: Readonly<Record<Scheme, Palette>> = {
  light: {
    background: {
      primary: "#f7eedb",
      secondary: "#fffaf0",
      tertiary: "#eadfc7",
      inset: "#efe4cd",
      hover: "#2117180f",
      selected: "#f26b1d29",
      error: "#c03f381f",
      success: "#34785c1f",
    },
    content: {
      primary: "#211718",
      secondary: "#6d6258",
      tertiary: "#938576",
      accent: "#d8492f",
      error: "#c03f38",
      success: "#34785c",
      onAccent: "#ffffff",
    },
    line: { whisper: "#2117181a", standard: "#2117182e", emphasis: "#21171861" },
    accent: { base: "#f26b1d", pressed: "#d8492f" },
    selection: { background: "#f26b1d", content: "#f7eedb" },
    status: {
      synced: "#34785c",
      syncing: "#d8492f",
      offline: "#946b1a",
      rejected: "#c03f38",
      peer: "#8d2676",
      sealed: "#3d2a2c",
    },
    stripe: { yellow: "#f3b01c", red: "#ee342f", plum: "#8d2676" },
    mark: {
      gray: "#9b9a97",
      brown: "#64473a",
      red: "#e03e3e",
      orange: "#d9730d",
      yellow: "#dfab01",
      green: "#4d6461",
      blue: "#0b6e99",
      purple: "#6940a5",
      pink: "#ad1a72",
    },
    wash: {
      gray: "#ebeced",
      brown: "#e9e5e3",
      red: "#fbe4e4",
      orange: "#f6e9d9",
      yellow: "#fbf3db",
      green: "#ddedea",
      blue: "#ddebf1",
      purple: "#eae4f2",
      pink: "#f4dfeb",
    },
  },
  dark: {
    background: {
      primary: "#211718",
      secondary: "#332929",
      tertiary: "#3e3534",
      inset: "#2c2223",
      hover: "#fffaf01a",
      selected: "#f26b1d3d",
      error: "#c03f383d",
      success: "#34785c3d",
    },
    content: {
      primary: "#fffaf0",
      secondary: "#bcb6af",
      tertiary: "#857d79",
      accent: "#f26b1d",
      error: "#d98a82",
      success: "#85ac97",
      onAccent: "#ffffff",
    },
    line: { whisper: "#fffaf01a", standard: "#fffaf033", emphasis: "#fffaf070" },
    accent: { base: "#f26b1d", pressed: "#d8492f" },
    selection: { background: "#f26b1d", content: "#f7eedb" },
    status: {
      synced: "#85ac97",
      syncing: "#f26b1d",
      offline: "#f3b01c",
      rejected: "#d98a82",
      peer: "#bb7ba7",
      sealed: "#cec8c0",
    },
    stripe: { yellow: "#f3b01c", red: "#ee342f", plum: "#8d2676" },
    mark: {
      gray: "#bebdb8",
      brown: "#8e6552",
      red: "#ec4040",
      orange: "#e3790d",
      yellow: "#dfab01",
      green: "#6b8b87",
      blue: "#0e87bc",
      purple: "#8552d7",
      pink: "#da208f",
    },
    wash: {
      gray: "#9b9a97",
      brown: "#64473a",
      red: "#be3434",
      orange: "#b7600a",
      yellow: "#b58b00",
      green: "#4d6461",
      blue: "#0b6e99",
      purple: "#6940a5",
      pink: "#ad1a72",
    },
  },
};

/** Points, on the 4-point grid every demo lays out on. */
export const space = { xs: 4, sm: 8, md: 12, lg: 16, xl: 20, xxl: 24, xxxl: 32 } as const;

/** The site's radii (0.5rem, 0.875rem, 1.25rem, pill), and its 3-point inline code chip. */
export const radius = { inline: 3, small: 8, medium: 14, large: 20, pill: 999 } as const;

/**
 * Figtree for every word, the platform's monospace for code. The interface scale runs caption to
 * display; the editor's blocks use `text` and the three headings.
 */
export const type = {
  family: "Figtree",
  weight: { regular: 400, medium: 500, semibold: 600, bold: 700 },
  size: {
    caption: 12,
    footnote: 13,
    label: 14,
    body: 15,
    text: 16,
    headline: 17,
    title: 18,
    heading3: 19,
    heading2: 22,
    heading1: 28,
    display: 32,
  },
  leading: { tight: 1.3, body: 1.5, text: 1.6 },
} as const;

const colors: readonly Color[] = [
  "gray",
  "brown",
  "red",
  "orange",
  "yellow",
  "green",
  "blue",
  "purple",
  "pink",
];

/** A color mark's value, when it names one of BlockNote's colors. */
export function decodeColor(value: unknown): Color | undefined {
  return colors.find((color) => color === value);
}
