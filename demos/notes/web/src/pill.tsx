import { Popover } from "@base-ui/react/popover";
import { useConvexConnectionState } from "convex/react";
import { memo, useSyncExternalStore, type ReactElement } from "react";

import { Icon } from "./icon";
import { paused, peers } from "./lib/client";
import { useFailure } from "./lib/failure";
import { useProtocol } from "./lib/protocol";

/** Where the device stands with the deployment, as the pill says it. */
type Link = "synced" | "syncing" | "offline" | "connecting" | "outdated" | "stopped";

/**
 * The sync status: the deployment link from Convex's `ConnectionState`, the writes still to send,
 * and the devices this one is linked to directly (`Session.state()`), as a glyph and a word whose
 * popover says the rest, a wait to sign in among it, and the code sync stopped by
 * (`client.failure()`). A peer's edit looks like any edit.
 */
export function Pill(): ReactElement {
  const connection = useConvexConnectionState();
  const session = useSyncExternalStore(peers.subscribe, () => peers.state);
  const outdated = useProtocol() === "mismatched";
  const failure = useFailure();
  const unsent = connection.inflightMutations;
  const link: Link = outdated
    ? "outdated"
    : failure !== null
      ? "stopped"
      : connection.isWebSocketConnected
        ? unsent > 0
          ? "syncing"
          : "synced"
        : connection.hasEverConnected || connection.connectionRetries > 0
          ? "offline"
          : "connecting";
  const waiting = useSyncExternalStore(paused.subscribe, () => paused.state) !== null;
  const links = session.kind === "open" ? session.links : 0;
  return (
    <Shown
      link={link}
      unsent={unsent}
      links={links}
      waiting={waiting}
      code={failure?.code ?? null}
      message={failure?.message ?? null}
    />
  );
}

const LABEL: Record<Link, string> = {
  synced: "Synced",
  syncing: "Syncing",
  offline: "Offline",
  connecting: "Connecting",
  outdated: "Update to keep syncing",
  stopped: "Sync stopped",
};

const GLYPH = {
  synced: "synced",
  syncing: "syncing",
  offline: "offline",
  connecting: "syncing",
  outdated: "refused",
  stopped: "refused",
} as const;

const Shown = memo(function Shown(props: {
  link: Link;
  unsent: number;
  links: number;
  waiting: boolean;
  code: string | null;
  message: string | null;
}): ReactElement {
  const { link, unsent, links, waiting, code, message } = props;
  const linked = links === 1 ? "Linked to 1 device" : `Linked to ${links} devices`;
  const label = links > 0 ? `${LABEL[link]} · ${linked}` : LABEL[link];
  const footnote =
    link === "offline" || link === "stopped"
      ? unsent > 0
        ? `Saved on this device · ${unsent} to send`
        : "Saved on this device"
      : link === "syncing"
        ? `${unsent} to send`
        : null;
  return (
    <Popover.Root>
      <Popover.Trigger className="pill" data-link={link} aria-label={label}>
        <Icon name={GLYPH[link]} size={16} className={link === "syncing" ? "turning" : undefined} />
        <span className="pillLabel">{LABEL[link]}</span>
        {links > 0 ? (
          <span className="pillPeer">
            <span className="pillDot" />
            {links}
          </span>
        ) : null}
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Positioner side="bottom" align="end" sideOffset={6} className="positioner">
          <Popover.Popup className="popup pillPopup">
            <p className="pillPopupTitle">
              <Icon name={GLYPH[link]} size={18} />
              {LABEL[link]}
            </p>
            {code === null ? null : <p className="pillCode">{code}</p>}
            {message === null ? null : <p className="footnote">{message}</p>}
            {footnote === null ? null : <p className="footnote">{footnote}</p>}
            {waiting ? <p className="footnote">Waiting to sign in</p> : null}
            <p className="pillPopupRow">
              <Icon name="devices" size={18} />
              {links > 0 ? linked : "No other device linked"}
            </p>
            <p className="footnote">
              Your other signed-in devices share edits directly, before the deployment answers.
            </p>
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  );
});
