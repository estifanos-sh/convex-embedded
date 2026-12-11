import type { Beside } from "../../../../docs/spec/storage/layout.md";
/** {@link Beside} */
export const FILES_DECLARATION = {
  // docs/spec/storage/layout.md, Pool
  pool: 48,
  // docs/spec/storage/layout.md, Outbox; docs/spec/storage/outbox.md, Files
  outbox: ["outbox-0", "outbox-1", "outbox-kept-0", "outbox-kept-1"],
} as const;
