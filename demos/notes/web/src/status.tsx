import {
  CloudCheck,
  CloudOff,
  RadioTower,
  RefreshCw,
  TriangleAlert,
  type LucideIcon,
} from "lucide-react";
import { type ReactElement } from "react";

import { Button } from "@/components/ui/button";

import { linkedTo, stanceWord, waiting, type Stance } from "../../lib/stance";
import { router, standing } from "./lib/client";
import { useSignal } from "../../lib/hooks";

/** Every stance kind, the badge's slot sized to the widest phrase among them. */
const kinds = [
  "synced",
  "unsettled",
  "unsigned",
  "elsewhere",
  "offline",
  "dialed",
  "outdated",
  "stopped",
] as const satisfies readonly Stance["kind"][];

/** Where sync stands: the device's {@link Stance}, rendering again only when it changes. */
export function useSync(): Stance {
  return useSignal(standing.state);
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
    case "elsewhere":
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
  const phase = stanceWord(sync.kind, "browser");
  if (sync.links === 0) return phase;
  return sync.kind === "synced" ? "Linked directly" : `${phase} · linked`;
}

/** What the phrase leaves out, in a sentence or two; null while all is well. */
export function sentences(sync: Stance): string | null {
  const here = waiting("unsent" in sync ? sync.unsent : 0, "browser");
  const said =
    sync.kind === "offline"
      ? `Offline. ${here}`
      : sync.kind === "outdated"
        ? `Reload to keep syncing. ${here}`
        : sync.kind === "stopped"
          ? `Syncing stopped. ${here} It starts again when this page reloads.`
          : sync.kind === "elsewhere"
            ? `Another account is signed in on another tab of this browser. This tab catches up once that tab is closed or hidden. ${here}`
            : null;
  const joined = [said, linkedTo(sync.links)].filter((part) => part !== null).join(" ");
  return joined === "" ? null : joined;
}

/** Every phrase the badge can say, which its slot is sized to. */
const phrases = [
  ...new Set(kinds.flatMap((kind) => [0, 1].map((linked) => phrase({ kind, links: linked })))),
];
