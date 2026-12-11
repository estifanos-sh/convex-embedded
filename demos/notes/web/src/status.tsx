import { useConvexConnectionState } from "convex/react";
import { memo, useSyncExternalStore, type ReactElement } from "react";

import { paused, peers } from "./lib/client";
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
  readonly message: string | null;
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
    message: failure?.message ?? null,
  };
}

/** The sync state in words. State is words; only a stop reads in the error colour. */
export function Status(): ReactElement {
  const sync = useSync();
  return (
    <Said
      link={sync.link}
      unsent={sync.unsent}
      links={sync.links}
      waiting={sync.waiting}
      message={sync.message}
    />
  );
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

function said(link: Link, unsent: number): string {
  switch (link) {
    case "synced":
      return "Up to date";
    case "unsettled":
      return `Sending ${edits(unsent)}`;
    case "offline":
      return unsent > 0
        ? `Offline. ${edits(unsent)} wait on this browser.`
        : "Offline. Your notes are on this browser.";
    case "dialed":
      return "Connecting";
    case "outdated":
      return "Reload to keep syncing: this version is out of date.";
    case "stopped":
      return "Syncing stopped.";
  }
}

const Said = memo(function Said(props: {
  link: Link;
  unsent: number;
  links: number;
  waiting: boolean;
  message: string | null;
}): ReactElement {
  const { link, links } = props;
  return (
    <div className="status" data-link={link} role="status">
      <p>{props.waiting && link !== "stopped" ? "Waiting to sign in" : said(link, props.unsent)}</p>
      {link === "stopped" && props.message !== null ? <p>{props.message}</p> : null}
      {links > 0 ? (
        <p>{links === 1 ? "Linked directly to 1 device" : `Linked directly to ${links} devices`}</p>
      ) : null}
    </div>
  );
});
