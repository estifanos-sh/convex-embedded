import type { Invited } from "../../../../docs/spec/sync/keys.yaml";

/**
 * An invite's share as the core's `share` effect names it ({@link Invited}): the link
 * `<url>#<text>`, a secret as the codes are, never logged, and the token its `keys.invite` call
 * answers, by which only the client that made that call presents it.
 */
export interface Invite {
  readonly link: string;
  readonly token: string;
}
