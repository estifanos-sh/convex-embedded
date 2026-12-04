import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/native";
import { Platform } from "react-native";

import { Account } from "./account";
import { Drill } from "./drill";
import { Linked } from "./linked";
import { Menus } from "./menus";
import { Navigator } from "./navigator";

const configured = process.env.EXPO_PUBLIC_CONVEX_URL?.trim();
if (!configured) {
  throw new Error(
    "Missing Convex deployment URL. Set VITE_CONVEX_URL in the repository's .env.local, and reload Metro.",
  );
}
const deploymentUrl =
  Platform.OS === "android"
    ? configured.replace(/^(https?:\/\/)(127\.0\.0\.1|localhost)(?=[:/]|$)/, "$110.0.2.2")
    : configured;

/** The demo's one composition site: the client and the owners every screen reads. */
class Composition {
  readonly client = new ConvexEmbeddedClient(deploymentUrl, { path: "embedded-demo.store" });
  readonly account = new Account(this.client);
  readonly linked = Linked.open(this.client);
  readonly navigator = new Navigator();
  readonly menus = new Menus();
  readonly drill = new Drill(this.client, this.account, this.navigator);

  constructor() {
    void this.client.open().catch(() => undefined);
    this.account.open();
  }
}

const scope = globalThis as typeof globalThis & { __convexEmbeddedDemo?: Composition };

// Fast Refresh re-evaluates this module; the store and its session outlive it.
const composed = scope.__convexEmbeddedDemo ?? (scope.__convexEmbeddedDemo = new Composition());

export const { client, account, linked, navigator, menus, drill } = composed;
