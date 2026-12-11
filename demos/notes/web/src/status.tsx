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
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

import { paused, peers, router } from "./lib/client";
import { useFailure } from "./lib/failure";
import { useProtocol } from "./lib/protocol";

/** Where the device stands with the deployment. */
type Link = "synced" | "unsettled" | "offline" | "dialed" | "outdated" | "stopped";

/** Where sync stands: the link, the writes still to send, and the devices linked directly. */
export type Sync = {
  readonly link: Link;
  readonly unsent: number;
  readonly links: number;
  readonly waiting: boolean;
  /** The typed code of what stopped sync. */
  readonly code: string | null;
};

/**
 * The sync state: the deployment link from Convex's `ConnectionState`, the writes still to send, a
 * wait to sign in, the devices this one is linked to directly (`Session.state()`), and what
 * stopped sync (`client.failure()`).
 */
export function useSync(): Sync {
  const connection = useConvexConnectionState();
  const session = useSyncExternalStore(peers.subscribe, () => peers.state);
  const outdated = useProtocol() === "mismatched";
  const failure = useFailure();
  const waiting = useSyncExternalStore(paused.subscribe, () => paused.state) !== null;
  const link: Link = outdated
    ? "outdated"
    : failure !== null
      ? "stopped"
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
    waiting,
    code: failure?.code ?? null,
  };
}

/**
 * Sync as a quiet glyph that opens Settings, and a word or two beside it once all is not well
 * (offline, sending, linked to a device); only a stop reads in the destructive colour.
 */
export function Badge(): ReactElement {
  const sync = useSync();
  const said = phrase(sync);
  const quiet = sync.link === "synced" && sync.links === 0;
  const Glyph = glyph(sync);
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Button
            variant={sync.link === "stopped" ? "destructive" : "ghost"}
            size={quiet ? "icon-sm" : "sm"}
            className={quiet ? "text-muted-foreground" : undefined}
            aria-label={said}
            onClick={() => router.go({ kind: "settings" })}
          />
        }
      >
        <Glyph data-icon={quiet ? undefined : "inline-start"} />
        {quiet ? null : said}
      </TooltipTrigger>
      <TooltipContent>{said}</TooltipContent>
    </Tooltip>
  );
}

function glyph(sync: Sync): LucideIcon {
  if (sync.links > 0) return RadioTower;
  switch (sync.link) {
    case "synced":
      return CloudCheck;
    case "unsettled":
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
      : sync.waiting && sync.link !== "stopped"
        ? "Waiting to sign in"
        : short[sync.link];
  if (sync.links === 0) return phase;
  const devices = sync.links === 1 ? "1 device" : `${sync.links} devices`;
  return sync.link === "synced" ? `Linked to ${devices}` : `${phase} · linked to ${devices}`;
}

const short = {
  synced: "Up to date",
  unsettled: "Sending",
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
