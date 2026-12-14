import type { KeyEvent } from "@opentui/core";
import { useKeyboard, useTerminalDimensions } from "@opentui/react";
import { usePaginatedQuery, useQuery } from "convex/react";
import { useCallback, useEffect, useState, useSyncExternalStore, type ReactNode } from "react";

import { state } from "../../convex/_embedded/keys.ts";
import { api } from "../../convex/_generated/api.ts";
import type { Doc, Id } from "../../convex/_generated/dataModel.ts";
import { decodeLock } from "../../lib/devices.ts";
import { spaceName, unsealed, type Space } from "../../lib/workspace.ts";
import { client, peers } from "./lib/client.ts";
import { Devices, Join, Share } from "./sheets.tsx";
import { SpaceView, type Focus } from "./space.tsx";
import { Boundary, Hints, INVERSE, Quiet, Row, said, tone, type Hint } from "./ui.tsx";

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
const SPACES = 64;

/**
 * The three panes, as a terminal mail client lays them out: spaces, the selected space's pages,
 * the open page. Keys move between them; the status line names the connection and the peers.
 */
export function Workspace(props: { me: Doc<"people"> }): ReactNode {
  useEffect(() => {
    void peers.open();
  }, []);
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: SPACES });
  const { status, loadMore } = spaces;
  useEffect(() => {
    if (status === "CanLoadMore") loadMore(SPACES);
  }, [status, loadMore]);
  const [focus, setFocus] = useState<Focus>("spaces");
  const [overlay, setOverlay] = useState<Overlay>(NONE);
  const [spaceId, setSpaceId] = useState<Id<"spaces"> | null>(null);
  const [spoken, setSpoken] = useState<Said>({ kind: "none" });
  const report = useCallback(
    (error: unknown) => setSpoken({ kind: "refused", text: said(error) }),
    [],
  );
  const { width } = useTerminalDimensions();
  // A machine not added yet holds no key of its account to root a sealed space's keyring with
  // (docs/spec/sync/keys.yaml, Rooted): a sealed space opens Devices, the way in, instead.
  const locked = decodeLock(useQuery(state, {})).kind === "locked";

  const rows = spaces.results;
  const chosenSpace = rows.find((row) => row.space._id === spaceId);
  const space = spaceId === null ? rows[0] : chosenSpace;
  const editable = space !== undefined && space.member.role !== "viewer";

  const keys = (key: KeyEvent): void => {
    if (overlay.kind === "create") return prompt(key);
    if (overlay.kind !== "none" || focus === "note") return;
    setSpoken({ kind: "none" });
    if (focus === "spaces") {
      const at = rows.findIndex((row) => row === space);
      const go = (by: number): void => {
        const next = rows[Math.max(0, Math.min(rows.length - 1, at + by))];
        if (next !== undefined) setSpaceId(next.space._id);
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
          return setOverlay(
            key.shift && locked
              ? { kind: "devices" }
              : { kind: "create", sealed: key.shift, name: "" },
          );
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

  const prompt = (key: KeyEvent): void => {
    if (overlay.kind !== "create") return;
    if (key.name === "escape") return setOverlay(NONE);
    const typed = (change: (now: { sealed: boolean; name: string }) => Overlay): void =>
      setOverlay((now) => (now.kind === "create" ? change(now) : now));
    if (key.name === "tab")
      return overlay.sealed || !locked
        ? typed((now) => ({ ...now, kind: "create", sealed: !now.sealed }))
        : setOverlay({ kind: "devices" });
    if (key.name === "backspace")
      return typed((now) => ({ kind: "create", sealed: now.sealed, name: now.name.slice(0, -1) }));
    if (key.name === "return") {
      const name = overlay.name.trim();
      if (name === "") return;
      setOverlay(NONE);
      const sealed = overlay.sealed;
      client
        .mutation(api.spaces.create, { kind: sealed ? "private" : "shared", name })
        .then((id) => {
          setSpaceId(id);
          setFocus("pages");
        })
        .catch(report);
      return;
    }
    if (key.ctrl || key.meta || key.sequence.length === 0 || key.sequence < " ") return;
    typed((now) => ({ kind: "create", sealed: now.sealed, name: now.name + key.sequence }));
  };
  useKeyboard(keys);

  // A space this device just made is listed under its hosted id once its insert settles
  // (docs/spec/storage/ids.md, Settled); `get` of the minted id answers the row it became.
  const following =
    spaceId !== null && chosenSpace === undefined ? (
      <Boundary fallback={() => null}>
        <FollowSpace id={spaceId} onMoved={setSpaceId} />
      </Boundary>
    ) : null;

  const wide = width >= 100;
  const close = (): void => setOverlay(NONE);
  return (
    <box flexDirection="column" flexGrow={1}>
      {following}
      <box flexDirection="row" flexGrow={1}>
        <Pane width={wide ? 24 : 20} focused={focus === "spaces"}>
          {status === "LoadingFirstPage" ? (
            <Quiet> …</Quiet>
          ) : rows.length === 0 ? (
            <Quiet> n new space</Quiet>
          ) : (
            rows.map((row) => (
              <SpaceLine
                key={row.space._id}
                space={row}
                current={row === space}
                focused={focus === "spaces"}
              />
            ))
          )}
        </Pane>
        {overlay.kind === "share" ? (
          <Share space={overlay.space} me={props.me.user} onClose={close} report={report} />
        ) : overlay.kind === "join" ? (
          <Join
            onClose={close}
            onJoined={(id) => {
              close();
              setSpaceId(id);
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
      <Status overlay={overlay} focus={focus} spoken={spoken} space={space} editable={editable} />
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
  const locked = space.name !== null && unsealed(space.name.name) === undefined;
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
}): ReactNode {
  const { overlay, focus, spoken, editable } = props;
  const hints: readonly Hint[] =
    overlay.kind === "create"
      ? [
          ["⏎", "create"],
          ["tab", overlay.sealed ? "sealed" : "shared"],
          ["esc", "cancel"],
        ]
      : overlay.kind !== "none"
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
          <box flexDirection="row" gap={3}>
            <text>
              <span fg={tone.muted}>{overlay.sealed ? "◆ sealed space " : "◇ space "}</span>
              {overlay.name}
              <span attributes={INVERSE}> </span>
            </text>
            <Hints hints={hints} />
          </box>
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

const watch = (listener: () => void): (() => void) => client.subscribeToConnectionState(listener);
const online = (): boolean => client.connectionState().isWebSocketConnected;
const rooms = (listener: () => void): (() => void) => client.subscribeToPeers(listener);
const reach = () => client.peers();

/**
 * Online or not, and who this machine is linked to directly (`client.peers()`,
 * docs/spec/sync/peers.yaml, Observed): its own other devices and the open space's members.
 */
function Connection(props: { space: Space | undefined }): ReactNode {
  const up = useSyncExternalStore(watch, online);
  const report = useSyncExternalStore(rooms, reach);
  const session = useSyncExternalStore(peers.state.subscribe, peers.state.get);
  const room = report?.find((each) => each.audience === props.space?.space._id);
  const me = props.space?.member.user;
  const direct = room?.members.filter((member) => member.via !== null) ?? [];
  const others = direct.filter((member) => member.user !== me).length;
  const mine = direct.some((member) => member.user === me);
  const linked = session.kind === "open" ? session.links : 0;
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
      <span fg={up ? tone.live : tone.away}>●</span>
      <span fg={tone.muted}> {up ? "online" : "offline"}</span>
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
