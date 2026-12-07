import type { Invited } from "../../../../docs/spec/sync/keys.yaml";

/**
 * An invite's share as the core's `share` effect names it ({@link Invited}), at mint: the link
 * `<url>#<text>`, a secret as the codes are, never logged, and the token its `keys.invite` call
 * later answers; a client presents it while a call of its own is outstanding.
 */
export interface Invite {
  readonly link: string;
  readonly token: string;
}
