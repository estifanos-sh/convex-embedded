import type { KeyEvent } from "@opentui/core";
import { useKeyboard, useTerminalDimensions } from "@opentui/react";
import { usePaginatedQuery, useQuery } from "convex/react";
import { useCallback, useEffect, useState, useSyncExternalStore, type ReactNode } from "react";

import { state } from "../../convex/_embedded/keys.ts";
import { api } from "../../convex/_generated/api.ts";
import type { Doc, Id } from "../../convex/_generated/dataModel.ts";
import { decodeLock } from "../../lib/devices.ts";
import { SPACES, spaceLocked, spaceName, type Space } from "../../lib/workspace.ts";
import { client, peers, standing } from "./lib/client.ts";
import { stanceWord } from "../../lib/stance.ts";
import { Devices, Join, Share } from "./sheets.tsx";
import { FIRST, SpaceView, type Focus, type Selection } from "./space.tsx";
import {
  Boundary,
  Further,
  Hints,
  INVERSE,
  Quiet,
  Row,
  said,
  tone,
  type Hint,
  useSignal,
} from "./ui.tsx";

/** The one sheet over the panes, or a one-line prompt in the status bar. */
type Overlay =
  | { readonly kind: "none" }
  | { readonly kind: "create"; readonly sealed: boolean; readonly name: string }
  | { readonly kind: "share"; readonly space: Space }
  | { readonly kind: "join" }
  | { readonly kind: "devices" };

/** The last thing the status bar says: nothing, or a refusal. */
type Said = { readonly kind: "none" } | { readonly kind: "refused"; readonly text: string };

const NONE: Overlay = { kind: "none" };

/**
 * The three panes, as a terminal mail client lays them out: spaces, the selected space's pages,
 * the open page. Keys move between them; the status line names the connection and the peers.
 */
export function Workspace(props: { me: Doc<"people"> }): ReactNode {
  useEffect(() => {
    void peers.open();
  }, []);
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: SPACES });
  const [focus, setFocus] = useState<Focus>("spaces");
  const [overlay, setOverlay] = useState<Overlay>(NONE);
  const [selection, setSelection] = useState<Selection<Id<"spaces">>>(FIRST);
  const choose = useCallback((id: Id<"spaces">) => setSelection({ kind: "chosen", id }), []);
  const [spoken, setSpoken] = useState<Said>({ kind: "none" });
  const report = useCallback(
    (error: unknown) => setSpoken({ kind: "refused", text: said(error) }),
    [],
  );
  const { width } = useTerminalDimensions();

  const rows = spaces.results;
  const space =
    selection.kind === "first" ? rows[0] : rows.find((row) => row.space._id === selection.id);
  const editable = space !== undefined && space.member.role !== "viewer";

  const keys = (key: KeyEvent): void => {
    if (overlay.kind === "create") return;
    if (overlay.kind !== "none" || focus === "note") return;
    setSpoken({ kind: "none" });
    if (focus === "spaces") {
      const at = rows.findIndex((row) => row === space);
      const go = (by: number): void => {
        if (at + by >= rows.length && spaces.status === "CanLoadMore") spaces.loadMore(SPACES);
        const next = rows[Math.max(0, Math.min(rows.length - 1, at + by))];
        if (next !== undefined) choose(next.space._id);
      };
      switch (key.name) {
        case "up":
        case "k":
          return go(-1);
        case "down":
        case "j":
          return go(1);
        case "right":
        case "l":
        case "tab":
        case "return":
          if (space !== undefined) setFocus("pages");
          return;
        case "n":
          return setOverlay({ kind: "create", sealed: key.shift, name: "" });
      }
    }
    switch (key.name) {
      case "s":
        if (space !== undefined) setOverlay({ kind: "share", space });
        return;
      case "o":
        return setOverlay({ kind: "join" });
      case "d":
        return setOverlay({ kind: "devices" });
      case "q":
        process.kill(process.pid, "SIGINT");
        return;
    }
  };

  const typed = (change: (now: Typed) => Typed): void =>
    setOverlay((now) => (now.kind === "create" ? { kind: "create", ...change(now) } : now));
  const create = ({ sealed, name }: Typed): void => {
    setOverlay(NONE);
    client
      .mutation(api.spaces.create, { kind: sealed ? "private" : "shared", name })
      .then((id) => {
        choose(id);
        setFocus("pages");
      })
      .catch(report);
  };
  useKeyboard(keys);

  // A space this device just made is listed under its hosted id once its insert settles
  // (docs/spec/storage/ids.md, Settled); `get` of the minted id answers the row it became. It
  // refuses a space the caller left, so it is read under its own boundary.
  const following =
    selection.kind === "chosen" && space === undefined ? (
      <Boundary fallback={() => null}>
        <FollowSpace id={selection.id} onMoved={choose} />
      </Boundary>
    ) : null;

  const wide = width >= 100;
  const close = (): void => setOverlay(NONE);
  return (
    <box flexDirection="column" flexGrow={1}>
      {following}
      <box flexDirection="row" flexGrow={1}>
        <Pane width={wide ? 24 : 20} focused={focus === "spaces"}>
          {spaces.status === "LoadingFirstPage" ? (
            <Quiet> …</Quiet>
          ) : rows.length === 0 && spaces.status === "Exhausted" ? (
            <Quiet> n new space</Quiet>
          ) : (
            <>
              {rows.map((row) => (
                <SpaceLine
                  key={row.space._id}
                  space={row}
                  current={row === space}
                  focused={focus === "spaces"}
                />
              ))}
              <Further status={spaces.status} />
            </>
          )}
        </Pane>
        {overlay.kind === "share" ? (
          <Share space={overlay.space} me={props.me.user} onClose={close} report={report} />
        ) : overlay.kind === "join" ? (
          <Join
            onClose={close}
            onJoined={(id) => {
              close();
              choose(id);
              setFocus("pages");
            }}
          />
        ) : overlay.kind === "devices" ? (
          <Devices onClose={close} />
        ) : space === undefined ? null : (
          <SpaceView
            key={space.space._id}
            space={space}
            focus={focus}
            onFocus={setFocus}
            report={report}
            pagesWidth={wide ? 32 : 24}
          />
        )}
      </box>
      <Status
        overlay={overlay}
        focus={focus}
        spoken={spoken}
        space={space}
        editable={editable}
        prompt={
          overlay.kind === "create" ? (
            <Boundary fallback={(error) => <Unprompted error={error} onClose={close} />}>
              <Prompt
                typed={overlay}
                onType={typed}
                onCreate={create}
                onDevices={() => setOverlay({ kind: "devices" })}
                onClose={close}
              />
            </Boundary>
          ) : null
        }
      />
    </box>
  );
}

function Pane(props: { width: number; focused: boolean; children: ReactNode }): ReactNode {
  return (
    <box
      width={props.width}
      flexShrink={0}
      flexDirection="column"
      paddingTop={1}
      border={["right"]}
      borderColor={props.focused ? tone.muted : tone.faint}
    >
      {props.children}
    </box>
  );
}

/**
 * A space's line: its name, or "Sealed · Locked" where its name reads as an envelope this device
 * holds no key to open (docs/spec/fields/sealed.yaml, Delivered).
 */
function SpaceLine(props: { space: Space; current: boolean; focused: boolean }): ReactNode {
  const { space, current, focused } = props;
  const locked = spaceLocked(space);
  const name = locked ? "Sealed · Locked" : (spaceName(space) ?? "");
  return (
    <Row
      text={name || "Untitled"}
      muted={locked || name === ""}
      glyph={space.space.kind === "private" ? "◆" : "◇"}
      current={current}
      focused={focused}
    />
  );
}

/** The bottom line: the keys this pane takes on the left, the connection and peers on the right. */
function Status(props: {
  overlay: Overlay;
  focus: Focus;
  spoken: Said;
  space: Space | undefined;
  editable: boolean;
  prompt: ReactNode;
}): ReactNode {
  const { overlay, focus, spoken, editable } = props;
  const hints: readonly Hint[] =
    overlay.kind !== "none"
      ? []
      : focus === "note"
        ? [
            ["esc", "back"],
            ...(editable
              ? ([
                  ["⏎", "split"],
                  ["tab", "indent"],
                  ["^t", "check"],
                ] as const)
              : []),
          ]
        : [
            ["↑↓", "move"],
            ["⏎", "open"],
            ["n", focus === "pages" ? "page" : "space"],
            ...(focus === "pages" && editable ? ([["x", "trash"]] as const) : []),
            ["s", "share"],
            ["o", "join"],
            ["d", "devices"],
            ["q", "quit"],
          ];
  return (
    <box flexDirection="row" height={1} paddingLeft={1} paddingRight={1}>
      <box flexGrow={1}>
        {overlay.kind === "create" ? (
          props.prompt
        ) : spoken.kind === "refused" ? (
          <text fg={tone.refused}>{spoken.text}</text>
        ) : (
          <Hints hints={hints} />
        )}
      </box>
      <Connection space={props.space} />
    </box>
  );
}

/** What the new-space prompt holds as it is typed. */
type Typed = { readonly sealed: boolean; readonly name: string };

/**
 * The new-space prompt in the status bar, shared or sealed (`tab`). Every space, shared or sealed,
 * names its keyring, which only a machine holding its account's key roots
 * (docs/spec/sync/keys.yaml, Rooted; docs/spec/fields/sealed.yaml, Call), so a machine not added
 * yet is offered Devices instead. The lock is read at each key, so one that settles after the
 * prompt opened decides what Return does.
 */
function Prompt(props: {
  typed: Typed;
  onType: (change: (now: Typed) => Typed) => void;
  onCreate: (typed: Typed) => void;
  onDevices: () => void;
  onClose: () => void;
}): ReactNode {
  const lock = decodeLock(useQuery(state, {}));
  useKeyboard((key: KeyEvent) => {
    if (key.name === "escape") return props.onClose();
    if (lock.kind === "locked") {
      if (key.name === "d") props.onDevices();
      return;
    }
    if (lock.kind === "unloaded") return;
    if (key.name === "tab") return props.onType((now) => ({ ...now, sealed: !now.sealed }));
    if (key.name === "backspace")
      return props.onType((now) => ({ ...now, name: now.name.slice(0, -1) }));
    if (key.name === "return") {
      const name = props.typed.name.trim();
      if (name !== "") props.onCreate({ sealed: props.typed.sealed, name });
      return;
    }
    if (key.ctrl || key.meta || key.sequence.length === 0 || key.sequence < " ") return;
    props.onType((now) => ({ ...now, name: now.name + key.sequence }));
  });
  switch (lock.kind) {
    case "unloaded":
      return <Hints hints={[["esc", "cancel"]]} />;
    case "locked":
      return (
        <box flexDirection="row" gap={3}>
          <text fg={tone.muted}>Add this machine from one of your devices to make a space</text>
          <Hints
            hints={[
              ["d", "devices"],
              ["esc", "cancel"],
            ]}
          />
        </box>
      );
    case "unlocked":
      return (
        <box flexDirection="row" gap={3}>
          <text>
            <span fg={tone.muted}>{props.typed.sealed ? "◆ sealed space " : "◇ space "}</span>
            {props.typed.name}
            <span attributes={INVERSE}> </span>
          </text>
          <Hints
            hints={[
              ["⏎", "create"],
              ["tab", props.typed.sealed ? "sealed" : "shared"],
              ["esc", "cancel"],
            ]}
          />
        </box>
      );
  }
}

/** The prompt once this machine's keys refused to load: why, and the way out. */
function Unprompted(props: { error: unknown; onClose: () => void }): ReactNode {
  useKeyboard((key: KeyEvent) => {
    if (key.name === "escape") props.onClose();
  });
  return (
    <box flexDirection="row" gap={3}>
      <text fg={tone.refused}>{said(props.error)}</text>
      <Hints hints={[["esc", "cancel"]]} />
    </box>
  );
}

const rooms = (listener: () => void): (() => void) => client.subscribeToPeers(listener);
const reach = () => client.peers();

/**
 * Where sync stands (lib/stance.ts), and who this machine is linked to directly (`client.peers()`,
 * docs/spec/sync/peers.yaml, Observed): its own other devices and the open space's members.
 */
function Connection(props: { space: Space | undefined }): ReactNode {
  const stance = useSignal(standing.state);
  const report = useSyncExternalStore(rooms, reach);
  const room = report?.find((each) => each.audience === props.space?.space._id);
  const me = props.space?.member.user;
  const direct = room?.members.filter((member) => member.via !== null) ?? [];
  const others = direct.filter((member) => member.user !== me).length;
  const mine = direct.some((member) => member.user === me);
  const linked = stance.links;
  const up = stance.kind === "synced" || stance.kind === "unsettled";
  const near = [mine ? "your device" : "", others === 0 ? "" : `${others} nearby`]
    .filter((part) => part !== "")
    .join(", ");
  return (
    <text>
      {linked === 0 && near === "" ? null : (
        <span fg={tone.muted}>
          ⇄ {near === "" ? `${linked} linked` : near}
          {"  "}
        </span>
      )}
      <span fg={up ? tone.live : stance.kind === "stopped" ? tone.refused : tone.away}>●</span>
      <span fg={tone.muted}> {stanceWord(stance.kind, "device")}</span>
    </text>
  );
}

function FollowSpace(props: { id: Id<"spaces">; onMoved: (id: Id<"spaces">) => void }): ReactNode {
  const { id, onMoved } = props;
  const got = useQuery(api.spaces.get, { id });
  const now = got?.space._id;
  useEffect(() => {
    if (now !== undefined && now !== id) onMoved(now);
  }, [id, now, onMoved]);
  return null;
}
