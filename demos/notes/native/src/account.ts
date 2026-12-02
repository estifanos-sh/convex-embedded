import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/native";

import { device } from "./device";

import { SCALAR, SignIn } from "../../lib/signin";
import { Signal } from "../../lib/signal";

/**
 * Who the demo is signed in as: `name` is who the user said they are, `accepted` whether the
 * deployment has accepted the token for it, which a device learns once it reaches the deployment
 * and keeps while offline.
 */
export type AccountState = { readonly name: string | null; readonly accepted: boolean };

/**
 * The demo's sign-in, kept across launches so a signed-in device stays signed in offline. Hermes
 * has no WebCrypto, so the token's signature is the device module's (`lib/signin.ts`, `SCALAR`).
 */
export class Account {
  readonly state = new Signal<AccountState>({ name: null, accepted: false });

  constructor(private readonly client: ConvexEmbeddedClient) {}

  /** Signs in again as the name this device last signed in with, if any. */
  open(): void {
    const name = device.name();
    if (name !== null) this.signIn(name);
  }

  signIn(name: string): void {
    const trimmed = name.trim();
    if (trimmed === "") return;
    const signIn = new SignIn(trimmed);
    device.remember(trimmed);
    this.state.write({ name: trimmed, accepted: false });
    this.client.setAuth(
      async () => {
        const signed = signIn.signed(Date.now());
        return `${signed}.${device.sign(signed, SCALAR)}`;
      },
      (accepted) => {
        if (this.state.get().name === trimmed) this.state.write({ name: trimmed, accepted });
      },
    );
  }

  signOut(): void {
    device.remember(null);
    this.state.write({ name: null, accepted: false });
    this.client.clearAuth();
  }
}
