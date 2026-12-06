import { Share } from "react-native";

import type { Trace } from "../client/trace";
import type { Invited } from "../../../../docs/spec/sync/keys.yaml";

/**
 * The platform's share sheet presenting an invite link ({@link Invited}), through React Native's
 * `Share`; a failure is the client's `keys.share` span's. The link is a secret, as the codes are:
 * no span names it.
 */
export class Sheet {
  constructor(private readonly trace: Trace) {}

  present(link: string): Promise<void> {
    return this.trace
      .span("keys.share", {}, async () => {
        await Share.share({ message: link });
      })
      .catch(() => undefined);
  }
}
