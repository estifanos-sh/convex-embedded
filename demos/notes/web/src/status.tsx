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

import type { Stance } from "../../lib/stance";
import { router, standing } from "./lib/client";

/** Every stance kind, the badge's slot sized to the widest phrase among them. */
const kinds = [
  "synced",
  "unsettled",
  "unsigned",
  "offline",
  "dialed",
  "outdated",
  "stopped",
] as const satisfies readonly Stance["kind"][];

/** Where sync stands: the device's {@link Stance}, rendering again only when it changes. */
export function useSync(): Stance {
  return useSyncExternalStore(standing.state.subscribe, standing.state.get);
}

/**
 * Sync in a glyph and a word or two that open Settings, always shown as the mobile apps show it
 * (Up to date, Offline, Linked to 1 device): muted while all is well, and only a stop reads in the
 * destructive colour.
 */
export function Badge(props: { compact?: boolean }): ReactElement {
  const sync = useSync();
  const said = phrase(sync);
  const quiet = sync.kind === "synced" && sync.links === 0;
  const Glyph = glyph(sync);
  // A narrow header keeps room for the page's name: there the glyph alone says it, its words in
  // its label.
  const short = props.compact === true;
  return (
    <Button
      variant={sync.kind === "stopped" ? "destructive" : "ghost"}
      size={short ? "icon-sm" : "sm"}
      className={quiet ? "text-muted-foreground" : undefined}
      aria-label={short ? said : undefined}
      onClick={() => router.go({ kind: "settings" })}
    >
      <Glyph data-icon={short ? undefined : "inline-start"} />
      {short ? null : (
        // The slot is as wide as the widest phrase, so a change of state, as with every keystroke,
        // never moves what is beside it.
        <span className="grid text-left">
          {phrases.map((each) => (
            <span key={each} aria-hidden="true" className="invisible col-start-1 row-start-1">
              {each}
            </span>
          ))}
          <span className="col-start-1 row-start-1">{said}</span>
        </span>
      )}
    </Button>
  );
}

function glyph(sync: Stance): LucideIcon {
  if (sync.links > 0) return RadioTower;
  switch (sync.kind) {
    case "synced":
      return CloudCheck;
    case "unsettled":
    case "unsigned":
    case "dialed":
      return RefreshCw;
    case "offline":
    case "outdated":
      return CloudOff;
    case "stopped":
      return TriangleAlert;
  }
}

/**
 * Sync in a word or two, as the badge and the Settings row say it, as the mobile apps do: the
 * state alone, never a count, which rises and falls with every keystroke ({@link sentences} says
 * it).
 */
export function phrase(sync: Pick<Stance, "kind" | "links">): string {
  const phase = short[sync.kind];
  if (sync.links === 0) return phase;
  return sync.kind === "synced" ? "Linked directly" : `${phase} · linked`;
}

const short = {
  synced: "Up to date",
  unsettled: "Sending",
  unsigned: "Waiting to sign in",
  offline: "Offline",
  dialed: "Connecting",
  outdated: "Needs a reload",
  stopped: "Stopped",
} satisfies Record<Stance["kind"], string>;

/** What the phrase leaves out, in a sentence or two; null while all is well. */
export function sentences(sync: Stance): string | null {
  const unsent = "unsent" in sync ? sync.unsent : 0;
  const here =
    unsent === 0
      ? "Your edits are saved on this browser."
      : unsent === 1
        ? "1 edit is waiting to send."
        : `${unsent} edits are waiting to send.`;
  const said =
    sync.kind === "offline"
      ? `Offline. ${here}`
      : sync.kind === "outdated"
        ? `Reload to keep syncing. ${here}`
        : sync.kind === "stopped"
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

/** Every phrase the badge can say, which its slot is sized to. */
const phrases = [
  ...new Set(kinds.flatMap((kind) => [0, 1].map((linked) => phrase({ kind, links: linked })))),
];
