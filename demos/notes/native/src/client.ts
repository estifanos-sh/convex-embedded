import {
  ConvexEmbeddedClient,
  EmbeddedError,
  UploadFetch,
} from "@estifanos-sh/convex-embedded/native";
import { AppState, Platform } from "react-native";

import { Clock } from "../../lib/clock";
import { Failures } from "../../lib/failure";
import { Invites } from "../../lib/invites";
import { Joins } from "../../lib/joins";
import { Peers } from "../../lib/peers";
import { Signal } from "../../lib/signal";
import { Status } from "../../lib/stance";
import { Telemetry } from "../../lib/telemetry";

import { Account } from "./account";
import { device } from "./device";
import type { Drill } from "./drill";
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

/**
 * Where an invite link points (docs/spec/sync/keys.yaml, Invited): the web app's `/join` on the
 * origin the repository's `.env.local` names as `NOTES_URL`, which this app claims as a universal
 * and app link (`app.config.js`), so the one link opens on whichever the person has; without one,
 * the app's own scheme, which only a device with Notes installed opens.
 */
const notes = process.env.EXPO_PUBLIC_NOTES_URL?.trim().replace(/\/+$/, "");
const joinUrl = notes ? `${notes}/join` : "convex-embedded-demo://join";

const site = process.env.EXPO_PUBLIC_CONVEX_SITE_URL?.trim();

/** The demo's one composition site: the client and the owners every screen reads. */
class Composition {
  readonly telemetry =
    site === undefined || site === ""
      ? undefined
      : new Telemetry(site, {
          platform: `react-native-${Platform.OS}`,
          device: `${Platform.OS}-${String(Platform.Version)}`,
          build: __DEV__ ? "development" : "production",
          deployment: deploymentUrl,
        });
  readonly client = new ConvexEmbeddedClient(deploymentUrl, {
    path: "embedded-demo.store",
    ...(this.telemetry === undefined ? {} : { otel: this.telemetry }),
  });
  readonly upload = new UploadFetch(this.client).fetch;
  readonly failures = new Failures(EmbeddedError);
  readonly account = new Account();
  readonly peers = new Peers(this.client);
  readonly standing = new Status(this.client, this.peers.state);
  readonly navigator = new Navigator();
  readonly menus = new Menus();
  readonly clock = new Clock();
  readonly joins = new Joins(this.client, this.failures);
  readonly invites = new Invites(this.client, this.failures, joinUrl);
  /**
   * The drill harness, held only in a bench build (`EXPO_PUBLIC_DRILL=1`, which the p2p harness
   * alone sets, `packages/embedded/bench/p2p/mobile.ts`): any other build folds the guard below
   * and carries no drill.
   */
  readonly drill = new Signal<Drill | undefined>(undefined);

  constructor() {
    // A failed open is the client's own failure state (`client.subscribeToFailure`, the stopped
    // stance); the catch only keeps the rejection handled.
    void this.client.open().catch(() => undefined);
    this.clock.open();
    if (process.env.EXPO_PUBLIC_DRILL === "1")
      void import("./drill").then(({ Drill }) =>
        this.drill.write(
          new Drill(this.client, this.upload, this.account, this.navigator, this.joins, this.peers),
        ),
      );
    this.peers
      .open()
      .catch((error: unknown) => device.log(`the peer session never opened: ${String(error)}`));
    AppState.addEventListener("change", (state) => {
      if (state !== "active") this.telemetry?.flush();
    });
  }
}

declare global {
  // Fast Refresh re-evaluates this module; the store and its session outlive it.
  var __convexEmbeddedDemo: Composition | undefined;
}

const composed = (globalThis.__convexEmbeddedDemo ??= new Composition());

export const {
  client,
  upload,
  failures,
  account,
  standing,
  navigator,
  menus,
  clock,
  drill,
  joins,
  invites,
} = composed;
export { joinUrl };
