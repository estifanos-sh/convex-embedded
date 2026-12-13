import { useConvexConnectionState } from "convex/react";
import {
  CloudCheck,
  CloudOff,
  RadioTower,
  RefreshCw,
  TriangleAlert,
  type LucideIcon,
} from "lucide-react";
import { useSyncExternalStore, type ReactElement } from "react";

import { Button } from "@/components/ui/button";

import { peers, router } from "./lib/client";
import { useFailure } from "./lib/failure";
import { usePaused } from "./lib/paused";
import { useProtocol } from "./lib/protocol";

/** Where the device stands with the deployment. */
type Link = "synced" | "unsettled" | "signing" | "offline" | "dialed" | "outdated" | "stopped";

/** Where sync stands: the link, the writes still to send, and the devices linked directly. */
export type Sync = {
  readonly link: Link;
  readonly unsent: number;
  readonly links: number;
  /** The typed code of what stopped sync. */
  readonly code: string | null;
};

/**
 * The sync state: the deployment link from Convex's `ConnectionState`, the writes still to send, a
 * wait to sign in (`client.paused()`), the devices this one is linked to directly (`Session.state()`), and what
 * stopped sync (`client.failure()`).
 */
export function useSync(): Sync {
  const connection = useConvexConnectionState();
  const session = useSyncExternalStore(peers.subscribe, () => peers.state);
  const outdated = useProtocol() === "mismatched";
  const failure = useFailure();
  const paused = usePaused();
  const link: Link = outdated
    ? "outdated"
    : failure !== null
      ? "stopped"
      : paused !== null
        ? "signing"
        : connection.isWebSocketConnected
          ? connection.inflightMutations > 0
            ? "unsettled"
            : "synced"
          : connection.hasEverConnected || connection.connectionRetries > 0
            ? "offline"
            : "dialed";
  return {
    link,
    unsent: connection.inflightMutations,
    links: session.kind === "open" ? session.links : 0,
    code: failure?.code ?? null,
  };
}

/**
 * Sync in a glyph and a word or two that open Settings, always shown as the mobile apps show it
 * (Up to date, Offline, Linked to 1 device): muted while all is well, and only a stop reads in the
 * destructive colour.
 */
export function Badge(props: { compact?: boolean }): ReactElement {
  const sync = useSync();
  const said = phrase(sync);
  const quiet = sync.link === "synced" && sync.links === 0;
  const Glyph = glyph(sync);
  // A narrow header keeps room for the page's name, and a word that came and went with each
  // keystroke would move it: there the glyph alone says it, its words in its label.
  const short = props.compact === true;
  return (
    <Button
      variant={sync.link === "stopped" ? "destructive" : "ghost"}
      size={short ? "icon-sm" : "sm"}
      className={quiet ? "text-muted-foreground" : undefined}
      aria-label={short ? said : undefined}
      onClick={() => router.go({ kind: "settings" })}
    >
      <Glyph data-icon={short ? undefined : "inline-start"} />
      {short ? null : said}
    </Button>
  );
}

function glyph(sync: Sync): LucideIcon {
  if (sync.links > 0) return RadioTower;
  switch (sync.link) {
    case "synced":
      return CloudCheck;
    case "unsettled":
    case "signing":
    case "dialed":
      return RefreshCw;
    case "offline":
    case "outdated":
      return CloudOff;
    case "stopped":
      return TriangleAlert;
  }
}

/** Sync in a word or two, as the badge and the Settings row say it, as the mobile apps do. */
export function phrase(sync: Sync): string {
  const phase =
    sync.link === "unsettled"
      ? `Sending ${edits(sync.unsent)}`
      : sync.link === "offline" && sync.unsent > 0
        ? `Offline · ${sync.unsent} waiting`
        : short[sync.link];
  if (sync.links === 0) return phase;
  const devices = sync.links === 1 ? "1 device" : `${sync.links} devices`;
  return sync.link === "synced" ? `Linked to ${devices}` : `${phase} · linked to ${devices}`;
}

const short = {
  synced: "Up to date",
  unsettled: "Sending",
  signing: "Waiting to sign in",
  offline: "Offline",
  dialed: "Connecting",
  outdated: "Needs a reload",
  stopped: "Stopped",
} satisfies Record<Link, string>;

/** What the phrase leaves out, in a sentence or two; null while all is well. */
export function sentences(sync: Sync): string | null {
  const here =
    sync.unsent === 0
      ? "Your edits are saved on this browser."
      : sync.unsent === 1
        ? "1 edit is waiting to send."
        : `${sync.unsent} edits are waiting to send.`;
  const said =
    sync.link === "offline"
      ? `Offline. ${here}`
      : sync.link === "outdated"
        ? `Reload to keep syncing. ${here}`
        : sync.link === "stopped"
          ? `Syncing stopped. ${here} It starts again when this page reloads.`
          : null;
  const linked =
    sync.links === 0
      ? null
      : sync.links === 1
        ? "Linked to 1 of your devices directly."
        : `Linked to ${sync.links} of your devices directly.`;
  const joined = [said, linked].filter((part) => part !== null).join(" ");
  return joined === "" ? null : joined;
}

function edits(count: number): string {
  return count === 1 ? "1 edit" : `${count} edits`;
}
