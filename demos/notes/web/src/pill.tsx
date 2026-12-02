import { Popover } from "@base-ui/react/popover";
import { useConvexConnectionState } from "convex/react";
import { memo, useSyncExternalStore, type ReactElement } from "react";

import { Icon } from "./icon";
import { peers } from "./lib/client";
import { useProtocol } from "./lib/protocol";

/** Where the device stands with the deployment, as the pill says it. */
type Link = "synced" | "syncing" | "offline" | "connecting" | "outdated";

/**
 * The status pill: the deployment link from Convex's `ConnectionState`, the writes still to send,
 * and the devices this one is linked to directly (`Session.state()`). It crossfades between
 * states; a peer's edit looks like any edit.
 */
/** `quiet`: synced and linked to no device, the pill is its icon alone (§8.7, Syncing / synced). */
export function Pill(props: { quiet: boolean }): ReactElement {
  const connection = useConvexConnectionState();
  const session = useSyncExternalStore(peers.subscribe, () => peers.state);
  const outdated = useProtocol() === "mismatched";
  const unsent = connection.inflightMutations;
  const link: Link = outdated
    ? "outdated"
    : connection.isWebSocketConnected
      ? unsent > 0
        ? "syncing"
        : "synced"
      : connection.hasEverConnected || connection.connectionRetries > 0
        ? "offline"
        : "connecting";
  const links = session.kind === "open" ? session.links : 0;
  return <Shown link={link} unsent={unsent} links={links} quiet={props.quiet} />;
}

const LABEL: Record<Link, string> = {
  synced: "Synced",
  syncing: "Syncing",
  offline: "Offline",
  connecting: "Connecting",
  outdated: "Update to keep syncing",
};

const GLYPH = {
  synced: "synced",
  syncing: "syncing",
  offline: "offline",
  connecting: "syncing",
  outdated: "refused",
} as const;

const Shown = memo(function Shown(props: {
  link: Link;
  unsent: number;
  links: number;
  quiet: boolean;
}): ReactElement {
  const { link, unsent, links } = props;
  const linked = links === 1 ? "Linked to 1 device" : `Linked to ${links} devices`;
  const label = links > 0 ? `${LABEL[link]} · ${linked}` : LABEL[link];
  const footnote =
    link === "offline"
      ? unsent > 0
        ? `Saved on this device · ${unsent} to send`
        : "Saved on this device"
      : link === "syncing"
        ? `${unsent} to send`
        : null;
  return (
    <div className="pillWrap">
      <Popover.Root>
        <Popover.Trigger
          className="pill"
          data-link={link}
          data-quiet={props.quiet && link === "synced" && links === 0 ? "" : undefined}
          aria-label={label}
        >
          <Icon
            name={GLYPH[link]}
            size={16}
            className={link === "syncing" ? "turning" : undefined}
          />
          <span className="pillLabel">{LABEL[link]}</span>
          {links > 0 ? (
            <span className="pillPeer">
              <span className="pillDot" />
              {links}
            </span>
          ) : null}
        </Popover.Trigger>
        <Popover.Portal>
          <Popover.Positioner side="bottom" align="start" sideOffset={6} className="positioner">
            <Popover.Popup className="popup pillPopup">
              <p className="pillPopupTitle">
                <Icon name={GLYPH[link]} size={18} />
                {LABEL[link]}
              </p>
              {footnote === null ? null : <p className="footnote">{footnote}</p>}
              <p className="pillPopupRow">
                <Icon name="nearby" size={18} />
                {links > 0 ? linked : "No device linked nearby"}
              </p>
              <p className="footnote">
                Your devices on one network share edits directly, before the deployment answers.
              </p>
            </Popover.Popup>
          </Popover.Positioner>
        </Popover.Portal>
      </Popover.Root>
      {link === "offline" && footnote !== null ? <p className="pillNote">{footnote}</p> : null}
    </div>
  );
});
