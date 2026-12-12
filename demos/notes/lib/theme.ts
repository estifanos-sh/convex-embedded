/**
 * The notes demos' one theme (owner-approved 2026-12-05, `designs/1205-native/system.md`): ink on
 * porcelain, and the one colour is a device's or person's mark. Dark inverts ink and porcelain.
 * The editor's color marks are BlockNote's own light and dark sets.
 *
 * Tokens marked obsolete stay so the apps compile; a screen stops using them. State is words, not
 * colour, so every `status` and `statusBackground` role but `rejected` is graphite.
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
    readonly scrim: string;
  };
  readonly content: {
    readonly primary: string;
    readonly secondary: string;
    readonly tertiary: string;
    readonly accent: string;
    readonly error: string;
    readonly success: string;
    readonly onAccent: string;
    readonly disabled: string;
  };
  readonly line: {
    readonly whisper: string;
    readonly standard: string;
    readonly emphasis: string;
    readonly focus: string;
  };
  readonly accent: { readonly base: string; readonly pressed: string };
  readonly selection: { readonly background: string; readonly content: string };
  /** Obsolete except `rejected`, as text: state is words. */
  readonly status: {
    readonly synced: string;
    readonly syncing: string;
    readonly offline: string;
    readonly rejected: string;
    readonly peer: string;
    readonly sealed: string;
  };
  /** Obsolete except `rejected`: the fills behind a status's own text. */
  readonly statusBackground: {
    readonly offline: string;
    readonly rejected: string;
    readonly peer: string;
    readonly sealed: string;
  };
  /** The shadow color of each elevation level; dark has none, its levels are lighter surfaces. */
  readonly shadow: { readonly e1: string; readonly e2: string; readonly e3: string };
  /** The app icon's orange, and the content on it: the sign-in's button. */
  readonly brand: { readonly base: string; readonly content: string };
  /** The sign-in mosaic's colors, one for each of `lib/mosaic.ts`' blobs. */
  readonly mosaic: {
    readonly ember: string;
    readonly amber: string;
    readonly brick: string;
    readonly gold: string;
    readonly flame: string;
    readonly ochre: string;
    readonly sand: string;
  };
  /** The device and person marks' six hues, in the order `lib/mark.ts` indexes them. */
  readonly device: Readonly<Record<Hue, string>>;
  /** Obsolete: a person's mark is a `device` hue (`lib/mark.ts`). */
  readonly presence: Readonly<Record<Person, string>>;
  /** Obsolete: the docs site's stripes. */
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

export type Person = Exclude<Color, "gray">;

/** The device hue names; a mark's hue is an index into this order. */
export const hues = ["fuchsia", "ochre", "lapis", "moss", "violet", "copper"] as const;

export type Hue = (typeof hues)[number];

export type Scheme = "light" | "dark";

export const palettes: Readonly<Record<Scheme, Palette>> = {
  light: {
    background: {
      primary: "#eef0ec",
      secondary: "#ffffff",
      tertiary: "#f5f6f4",
      inset: "#e4e7e2",
      hover: "#17191a0f",
      selected: "#17191a1a",
      error: "#b423181f",
      success: "#17191a0f",
      scrim: "#17191a66",
    },
    content: {
      primary: "#17191a",
      secondary: "#666c69",
      tertiary: "#8a908d",
      accent: "#17191a",
      error: "#b42318",
      success: "#666c69",
      onAccent: "#ffffff",
      disabled: "#17191a61",
    },
    line: { whisper: "#17191a14", standard: "#daded9", emphasis: "#17191a61", focus: "#17191a" },
    accent: { base: "#17191a", pressed: "#383c3e" },
    selection: { background: "#17191a", content: "#eef0ec" },
    status: {
      synced: "#666c69",
      syncing: "#666c69",
      offline: "#666c69",
      rejected: "#b42318",
      peer: "#666c69",
      sealed: "#666c69",
    },
    statusBackground: {
      offline: "#17191a0f",
      rejected: "#b423181f",
      peer: "#17191a0f",
      sealed: "#17191a0f",
    },
    shadow: { e1: "#17191a1f", e2: "#17191a29", e3: "#17191a38" },
    brand: { base: "#e4532f", content: "#ffffff" },
    mosaic: {
      ember: "#e4532f",
      amber: "#f2a33b",
      brick: "#962c1a",
      gold: "#d9b64a",
      flame: "#ec783c",
      ochre: "#c8963c",
      sand: "#f5be6e",
    },
    device: {
      fuchsia: "#b5179e",
      ochre: "#a86a12",
      lapis: "#2b59c3",
      moss: "#4d7c0f",
      violet: "#6d3fd1",
      copper: "#9c4a1a",
    },
    presence: {
      brown: "#64473a",
      red: "#e03e3e",
      orange: "#d9730d",
      yellow: "#dfab01",
      green: "#4d6461",
      blue: "#0b6e99",
      purple: "#6940a5",
      pink: "#ad1a72",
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
      primary: "#141615",
      secondary: "#1e2120",
      tertiary: "#191b1a",
      inset: "#101211",
      hover: "#eef0ec14",
      selected: "#eef0ec1f",
      error: "#f970661f",
      success: "#eef0ec14",
      scrim: "#14161599",
    },
    content: {
      primary: "#eef0ec",
      secondary: "#9ca29f",
      tertiary: "#7a807d",
      accent: "#eef0ec",
      error: "#f97066",
      success: "#9ca29f",
      onAccent: "#17191a",
      disabled: "#eef0ec61",
    },
    line: { whisper: "#eef0ec14", standard: "#2e3230", emphasis: "#eef0ec70", focus: "#eef0ec" },
    accent: { base: "#eef0ec", pressed: "#d1d4cf" },
    selection: { background: "#eef0ec", content: "#17191a" },
    status: {
      synced: "#9ca29f",
      syncing: "#9ca29f",
      offline: "#9ca29f",
      rejected: "#f97066",
      peer: "#9ca29f",
      sealed: "#9ca29f",
    },
    statusBackground: {
      offline: "#eef0ec14",
      rejected: "#f970661f",
      peer: "#eef0ec14",
      sealed: "#eef0ec14",
    },
    shadow: { e1: "#00000000", e2: "#00000000", e3: "#00000000" },
    brand: { base: "#e4532f", content: "#ffffff" },
    mosaic: {
      ember: "#c84628",
      amber: "#d68c32",
      brick: "#782416",
      gold: "#be9e40",
      flame: "#d26834",
      ochre: "#b08032",
      sand: "#d6a05a",
    },
    device: {
      fuchsia: "#cb5dbb",
      ochre: "#b98841",
      lapis: "#6486d3",
      moss: "#71963f",
      violet: "#9675de",
      copper: "#b67956",
    },
    presence: {
      brown: "#8e6552",
      red: "#ec4040",
      orange: "#e3790d",
      yellow: "#dfab01",
      green: "#6b8b87",
      blue: "#0e87bc",
      purple: "#8552d7",
      pink: "#da208f",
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

/** The older radii; obsolete for the elements `corner` names. */
export const radius = { inline: 3, small: 8, medium: 14, large: 20, pill: 999 } as const;

/** Corner radii per platform, in points: a sheet, a group, a button (999 is full) and a field. */
export const corner = {
  sheet: { ios: 38, android: 28, web: 16 },
  group: { ios: 12, web: 12 },
  button: { ios: 14, android: 999, web: 10 },
  field: { ios: 12, web: 10 },
} as const;

/**
 * The platform's own face for every word (SF Pro, Roboto, the web stack below), the platform's
 * monospace for code. The interface scale runs caption to display; the editor's blocks use `text`
 * and the three headings. `scale` is the iOS scale of system.md: size, line height, weight, tracking.
 */
export const type = {
  family: "system",
  stack: 'system-ui, -apple-system, "Segoe UI", Roboto, sans-serif',
  scale: {
    largeTitle: { size: 34, line: 41, weight: 700, tracking: -0.4 },
    title: { size: 22, line: 28, weight: 600, tracking: 0 },
    pageTitle: { size: 28, line: 34, weight: 700, tracking: 0 },
    body: { size: 17, line: 25, weight: 400, tracking: 0 },
    subhead: { size: 15, line: 20, weight: 400, tracking: 0 },
    footnote: { size: 13, line: 18, weight: 400, tracking: 0 },
  },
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
  /** Letter spacing in em. */
  tracking: { display: -0.02, heading: -0.01, base: 0 },
  /** The monospace of code, codes and fingerprints, by host. */
  mono: {
    web: 'ui-monospace, "SFMono-Regular", "SF Mono", Menlo, Consolas, monospace',
    ios: "Menlo",
    android: "monospace",
  },
} as const;

/** Durations in milliseconds. Reduced motion replaces each transition with a crossfade. */
export const motion = { quick: 120, standard: 200, emphasized: 320 } as const;

/** Cubic béziers as x1, y1, x2, y2. */
export const curve = {
  standard: [0.2, 0, 0, 1],
  emphasized: [0.05, 0.7, 0.1, 1],
} as const;

/** The geometry of each elevation level in points; its color is `palette.shadow`. */
export const elevation = {
  e1: { y: 1, blur: 3 },
  e2: { y: 4, blur: 12 },
  e3: { y: 12, blur: 32 },
} as const;

/** The same metrics on every platform, in points (web px, Android dp). */
export const layout = {
  sidebar: 264,
  sidebarMin: 220,
  sidebarMax: 360,
  /** The iPad sidebar, which holds a toolbar of round glass buttons. */
  sidebarIos: 320,
  sidebarIosMin: 280,
  inspector: 360,
  column: 720,
  gutter: 24,
  indent: 16,
  row: 30,
  touchIos: 44,
  touchAndroid: 48,
  bar: 44,
} as const;

/** Icon sizes in points. */
export const icon = { sm: 16, md: 18, lg: 20, xl: 24 } as const;

/** The focus ring: its width and its offset from the control, in points. */
export const focus = { width: 2, offset: 2 } as const;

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
