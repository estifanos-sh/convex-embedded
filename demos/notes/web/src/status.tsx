import { useConvexConnectionState } from "convex/react";
import { memo, useSyncExternalStore, type ReactElement } from "react";

import { paused, peers } from "./lib/client";
import { useFailure } from "./lib/failure";
import { useProtocol } from "./lib/protocol";

/** Where the device stands with the deployment. */
type Link = "synced" | "syncing" | "offline" | "connecting" | "outdated" | "stopped";

/**
 * The sync state in words: the deployment link from Convex's `ConnectionState`, the writes still
 * to send, a wait to sign in, the devices this one is linked to directly (`Session.state()`), and
 * what stopped sync (`client.failure()`). State is words; only a stop reads in the error colour.
 */
export function Status(): ReactElement {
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
          ? "syncing"
          : "synced"
        : connection.hasEverConnected || connection.connectionRetries > 0
          ? "offline"
          : "connecting";
  return (
    <Said
      link={link}
      unsent={connection.inflightMutations}
      links={session.kind === "open" ? session.links : 0}
      waiting={waiting}
      message={failure?.message ?? null}
    />
  );
}

function edits(count: number): string {
  return count === 1 ? "1 edit" : `${count} edits`;
}

function said(link: Link, unsent: number): string {
  switch (link) {
    case "synced":
      return "Up to date";
    case "syncing":
      return `Sending ${edits(unsent)}`;
    case "offline":
      return unsent > 0
        ? `No connection. ${edits(unsent)} wait on this browser.`
        : "No connection. Your notes are on this browser.";
    case "connecting":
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
