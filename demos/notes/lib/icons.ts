/**
 * The one icon map of the notes demos: each meaning names an SF Symbol (iOS, `expo-symbols`) and a
 * Material Symbol (Android and the web, Rounded), or, where SF Symbols has none, the dots iOS draws
 * in its place. `fill` is the Material fill axis. The Swift and Kotlin libraries get it from
 * `demos/notes/lib/theme.write.ts`.
 */
export interface Glyph {
  readonly sf: string;
  readonly material: string;
  readonly fill?: true;
}

/** A glyph iOS draws: round dots of `radius` centred at `dots` on Material's 24-point grid. */
export interface Drawn {
  readonly dots: readonly (readonly [number, number])[];
  readonly radius: number;
  readonly material: string;
}

/** Material's `drag_indicator`, two columns of three dots: SF Symbols has no six-dot grip. */
export const grip = {
  dots: [
    [9, 6],
    [15, 6],
    [9, 12],
    [15, 12],
    [9, 18],
    [15, 18],
  ],
  radius: 2,
  material: "drag_indicator",
} as const satisfies Drawn;

export const icons = {
  page: { sf: "doc.text", material: "description" },
  space: { sf: "square.stack", material: "stacks" },
  locked: { sf: "lock.fill", material: "lock" },
  shared: { sf: "person.2", material: "group" },
  new: { sf: "plus", material: "add" },
  compose: { sf: "square.and.pencil", material: "edit_note" },
  search: { sf: "magnifyingglass", material: "search" },
  history: { sf: "clock.arrow.circlepath", material: "history" },
  trash: { sf: "trash", material: "delete" },
  restore: { sf: "arrow.uturn.backward", material: "restore" },
  favorite: { sf: "star", material: "star" },
  favorited: { sf: "star.fill", material: "star", fill: true },
  invite: { sf: "person.badge.plus", material: "person_add" },
  devices: { sf: "laptopcomputer.and.iphone", material: "devices" },
  nearby: { sf: "antenna.radiowaves.left.and.right", material: "wifi_tethering" },
  sealed: { sf: "lock.shield", material: "shield_lock" },
  verified: { sf: "checkmark.seal", material: "verified" },
  showCode: { sf: "qrcode", material: "qr_code_2" },
  scanCode: { sf: "qrcode.viewfinder", material: "qr_code_scanner" },
  synced: { sf: "checkmark.icloud", material: "cloud_done" },
  unsettled: { sf: "arrow.triangle.2.circlepath", material: "sync" },
  offline: { sf: "icloud.slash", material: "cloud_off" },
  refused: { sf: "exclamationmark.triangle", material: "warning" },
  comment: { sf: "bubble.left", material: "chat_bubble" },
  drag: grip,
  more: { sf: "ellipsis", material: "more_horiz" },
  disclosure: { sf: "chevron.right", material: "chevron_right" },
  image: { sf: "photo", material: "image" },
  file: { sf: "paperclip", material: "attach_file" },
  text: { sf: "textformat", material: "title" },
  bulleted: { sf: "list.bullet", material: "format_list_bulleted" },
  numbered: { sf: "list.number", material: "format_list_numbered" },
  todo: { sf: "checkmark.square", material: "check_box" },
  toggle: { sf: "chevron.right.circle", material: "arrow_right" },
  quote: { sf: "text.quote", material: "format_quote" },
  callout: { sf: "lightbulb", material: "lightbulb" },
  code: { sf: "chevron.left.forwardslash.chevron.right", material: "code" },
  divider: { sf: "minus", material: "horizontal_rule" },
  table: { sf: "tablecells", material: "table" },
  settings: { sf: "gearshape", material: "settings" },
  account: { sf: "person.crop.circle", material: "account_circle" },
  heading1: { sf: "textformat.size.larger", material: "format_h1" },
  heading2: { sf: "textformat.size", material: "format_h2" },
  heading3: { sf: "textformat.size.smaller", material: "format_h3" },
  bold: { sf: "bold", material: "format_bold" },
  italic: { sf: "italic", material: "format_italic" },
  underline: { sf: "underline", material: "format_underlined" },
  strike: { sf: "strikethrough", material: "strikethrough_s" },
  link: { sf: "link", material: "link" },
  copy: { sf: "doc.on.doc", material: "content_copy" },
  turn: { sf: "arrow.triangle.swap", material: "swap_horiz" },
  open: { sf: "arrow.up.right.square", material: "open_in_new" },
  close: { sf: "xmark", material: "close" },
  back: { sf: "chevron.left", material: "arrow_back" },
  expand: { sf: "chevron.down", material: "expand_more" },
  check: { sf: "checkmark", material: "check" },
  home: { sf: "house", material: "home" },
  sidebar: { sf: "sidebar.left", material: "left_panel_close" },
  signOut: { sf: "rectangle.portrait.and.arrow.right", material: "logout" },
  reaction: { sf: "face.smiling", material: "add_reaction" },
  keyboard: { sf: "keyboard", material: "keyboard" },
  tag: { sf: "tag", material: "sell" },
} as const satisfies Record<string, Glyph | Drawn>;
