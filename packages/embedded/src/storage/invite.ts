import type { Invited } from "../../../../docs/spec/sync/keys.yaml";
import type { Share } from "../../../../docs/spec/runtime/calls.yaml";

/** {@link Invited} {@link Share} */
export interface Invite {
  readonly link: string;
  readonly token: string;
}
