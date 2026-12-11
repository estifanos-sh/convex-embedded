import { Share } from "react-native";

import type { Trace } from "../client/trace";
import type { Invite } from "../../../../docs/spec/runtime/hermes.yaml";

/** {@link Invite} */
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
