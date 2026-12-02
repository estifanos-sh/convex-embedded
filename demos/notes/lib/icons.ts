/**
 * The one icon map of the notes demos: each meaning names an SF Symbol (iOS, `expo-symbols`) and a
 * Material Symbol (Android and the web, Rounded). `fill` is the Material fill axis. The Swift and
 * Kotlin libraries get it from `demos/notes/lib/theme.write.ts`.
 */
export interface Glyph {
  readonly sf: string;
  readonly material: string;
  readonly fill?: true;
}

export const icons = {
  page: { sf: "doc.text", material: "description" },
  space: { sf: "square.stack", material: "stacks" },
  locked: { sf: "lock.fill", material: "lock" },
  shared: { sf: "person.2", material: "group" },
  new: { sf: "plus", material: "add" },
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
  syncing: { sf: "arrow.triangle.2.circlepath", material: "sync" },
  offline: { sf: "icloud.slash", material: "cloud_off" },
  refused: { sf: "exclamationmark.triangle", material: "warning" },
  comment: { sf: "bubble.left", material: "chat_bubble" },
  drag: { sf: "line.3.horizontal", material: "drag_indicator" },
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
} as const satisfies Record<string, Glyph>;
