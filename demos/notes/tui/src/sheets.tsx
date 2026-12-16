import { useAuthActions } from "@convex-dev/auth/react";
import type { KeyEvent } from "@opentui/core";
import { useKeyboard } from "@opentui/react";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { useMemo, useState, type ReactNode } from "react";

import { api } from "../../convex/_generated/api.ts";
import type { Id } from "../../convex/_generated/dataModel.ts";
import { devices, invite as mint, state, unlock } from "../../convex/_embedded/keys.ts";
import { detail, saying, type Attempt, type Failure } from "../../lib/failure.ts";
import { decodeInvite, GONE, NOT_AN_INVITE } from "../../lib/invite.ts";
import { failures, joins, site } from "./lib/client.ts";
import { decodeLock, decodeScanned, ordered } from "../../lib/devices.ts";
import { Qr } from "../../lib/qr.ts";
import { spaceName, type Space } from "../../lib/workspace.ts";
import { BOLD, Boundary, Hints, INVERSE, Quiet, said, tone, useSignal, type Hint } from "./ui.tsx";

/** A sheet's frame: its title, its body, and its keys under it. */
function Sheet(props: { title: string; hints: readonly Hint[]; children: ReactNode }): ReactNode {
  return (
    <box
      flexDirection="column"
      flexGrow={1}
      paddingLeft={2}
      paddingRight={2}
      paddingTop={1}
      paddingBottom={1}
      gap={1}
    >
      <text attributes={BOLD}>{props.title}</text>
      <scrollbox flexGrow={1}>
        <Boundary fallback={(error) => <text fg={tone.refused}>{said(error)}</text>}>
          <box flexDirection="column" gap={1} flexShrink={0}>
            {props.children}
          </box>
        </Boundary>
      </scrollbox>
      <Hints hints={props.hints} />
    </box>
  );
}

/** `text` as a QR code in half blocks: two rows of modules a line, with a quiet zone of two. */
function Code(props: { text: string }): ReactNode {
  const lines = useMemo(() => {
    const qr = new Qr(props.text);
    const dark = (x: number, y: number): boolean =>
      x >= 0 && y >= 0 && x < qr.size && y < qr.size && qr.dark(x, y);
    const out: string[] = [];
    for (let y = -2; y < qr.size + 2; y += 2) {
      let line = "";
      for (let x = -2; x < qr.size + 2; x++) {
        const top = dark(x, y);
        const bottom = dark(x, y + 1);
        line += top ? (bottom ? " " : "▄") : bottom ? "▀" : "█";
      }
      out.push(line);
    }
    return out;
  }, [props.text]);
  return (
    <box flexDirection="column" flexShrink={0}>
      {lines.map((line, at) => (
        <text key={at} fg="#ffffff" bg="#000000">
          {line}
        </text>
      ))}
    </box>
  );
}

type Role = "owner" | "editor" | "viewer";
const ROLES: readonly Role[] = ["viewer", "editor", "owner"];

/** The last link this sheet minted: none yet, asked, or shown. */
type Minted =
  | { readonly kind: "none" }
  | { readonly kind: "asked" }
  | { readonly kind: "shown"; readonly link: string; readonly role: "editor" | "viewer" };

/**
 * Verifying a member in person: this account's fingerprint shown, their 40 digits typed and
 * given to `keys.unlock`, which pins their account (docs/spec/sync/keys.yaml, Trusted, Unlock).
 */
type Verifying =
  | { readonly kind: "closed" }
  | { readonly kind: "drafted"; readonly name: string; readonly text: string }
  | { readonly kind: "sent"; readonly name: string }
  | { readonly kind: "refused"; readonly name: string; readonly said: string };

/**
 * A space's people: every member with their role, which an owner changes (`r`) or removes (`x`),
 * and, for an owner, a fresh invite link that adds one person (`i` as editor, `v` as viewer),
 * shown as text and as a code a phone scans (docs/spec/sync/keys.yaml, Invited). In a private
 * space a member this device has not verified is marked, and `f` verifies the one chosen by their
 * fingerprint (docs/spec/sync/keys.yaml, Added, Trusted).
 */
export function Share(props: {
  space: Space;
  me: string;
  onClose: () => void;
  report: (error: unknown) => void;
}): ReactNode {
  const { space, report } = props;
  const id = space.space._id;
  const members = useQuery(api.members.list, { space: id });
  const owner = space.member.role === "owner";
  const open = usePaginatedQuery(api.invites.list, owner ? { space: id } : "skip", {
    initialNumItems: 16,
  });
  const share = useMutation(mint);
  const create = useMutation(api.invites.create);
  const update = useMutation(api.members.update);
  const remove = useMutation(api.members.remove);
  const pin = useMutation(unlock);
  const lock = decodeLock(useQuery(state, {}));
  const [at, setAt] = useState(0);
  const [minted, setMinted] = useState<Minted>({ kind: "none" });
  const [verifying, setVerifying] = useState<Verifying>({ kind: "closed" });
  const rows = members ?? [];
  const chosen = rows[Math.min(at, rows.length - 1)];
  const sealed = space.space.kind === "private";
  const unverified = lock.kind === "unlocked" ? lock.unverified : undefined;

  const verify = (name: string, text: string): void => {
    const value = decodeScanned(text);
    if (value?.kind !== "fingerprint") {
      setVerifying({ kind: "refused", name, said: "A fingerprint is 40 digits." });
      return;
    }
    setVerifying({ kind: "sent", name });
    pin({ value: value.text }).then(
      () => setVerifying({ kind: "closed" }),
      (error: unknown) => setVerifying({ kind: "refused", name, said: said(error) }),
    );
  };

  const invite = (role: "editor" | "viewer"): void => {
    setMinted({ kind: "asked" });
    share({ audience: id, url: new URL("/join", site).href })
      .then(async ({ token, link }) => {
        await create({ space: id, token, role });
        setMinted({ kind: "shown", link, role });
      })
      .catch((error: unknown) => {
        setMinted({ kind: "none" });
        report(error);
      });
  };

  useKeyboard((key: KeyEvent) => {
    if (verifying.kind !== "closed") {
      if (key.name === "escape") setVerifying({ kind: "closed" });
      return;
    }
    if (key.name === "escape" || key.name === "q") return props.onClose();
    if (key.name === "up" || key.name === "k") return setAt(Math.max(0, at - 1));
    if (key.name === "down" || key.name === "j") return setAt(Math.min(rows.length - 1, at + 1));
    if (key.name === "f" && sealed && chosen !== undefined && chosen.user !== props.me)
      return setVerifying({ kind: "drafted", name: chosen.name, text: "" });
    if (!owner) return;
    if (key.name === "i") return invite("editor");
    if (key.name === "v") return invite("viewer");
    if (chosen === undefined) return;
    if (key.name === "r") {
      const next = ROLES[(ROLES.indexOf(chosen.role) + 1) % ROLES.length] ?? "viewer";
      update({ id: chosen._id, role: next }).catch(report);
    } else if (key.name === "x" && chosen.user !== props.me)
      remove({ id: chosen._id }).catch(report);
  });

  const name = spaceName(space);
  return (
    <Sheet
      title={name === undefined ? "Share" : `Share ${name}`}
      hints={[
        ["↑↓", "member"],
        ...(verifying.kind !== "closed"
          ? ([
              ["⏎", "verify"],
              ["esc", "cancel"],
            ] as const)
          : []),
        ...(sealed && verifying.kind === "closed" ? ([["f", "verify"]] as const) : []),
        ...(owner
          ? ([
              ["r", "role"],
              ["x", "remove"],
              ["i", "invite editor"],
              ["v", "invite viewer"],
            ] as const)
          : []),
        ["esc", "close"],
      ]}
    >
      <box flexDirection="column" flexShrink={0}>
        {members === undefined ? (
          <Quiet>…</Quiet>
        ) : (
          rows.map((member, index) => (
            <text key={member._id} attributes={index === at ? INVERSE : 0}>
              {" "}
              {member.name}
              {member.user === props.me ? <span fg={tone.muted}> (you)</span> : null}
              <span fg={tone.muted}>
                {"  "}
                {member.role}
              </span>
              {sealed && member.user !== props.me && unverified?.has(member.user) ? (
                <span fg={tone.away}>
                  {unverified.get(member.user) === "changed" ? " key changed" : " not verified yet"}
                </span>
              ) : null}{" "}
            </text>
          ))
        )}
      </box>
      {verifying.kind === "closed" || lock.kind !== "unlocked" ? null : (
        <box flexDirection="column" gap={1} flexShrink={0}>
          <text fg={tone.muted}>
            Show {verifying.name} your fingerprint, then type theirs. If the numbers match, their
            devices are theirs.
          </text>
          <text>Your fingerprint {lock.fingerprint}</text>
          {verifying.kind === "sent" ? (
            <Quiet>…</Quiet>
          ) : (
            <input
              focused
              value={verifying.kind === "drafted" ? verifying.text : ""}
              placeholder={`${verifying.name}'s 40 digits`}
              onInput={(text) => setVerifying({ kind: "drafted", name: verifying.name, text })}
              onSubmit={(text) => verify(verifying.name, text)}
            />
          )}
          {verifying.kind === "refused" ? <text fg={tone.refused}>{verifying.said}</text> : null}
        </box>
      )}
      {owner && open.results.length > 0 ? (
        <text fg={tone.muted}>
          {open.results.length} open {open.results.length === 1 ? "link" : "links"}
        </text>
      ) : null}
      {minted.kind === "asked" ? <Quiet>…</Quiet> : null}
      {minted.kind === "shown" ? (
        <box flexDirection="column" gap={1} flexShrink={0}>
          <text fg={tone.muted}>Adds one person as {minted.role}. Scan, or send the link:</text>
          <text wrapMode="char" fg={tone.accent}>
            {minted.link}
          </text>
          <Code text={minted.link} />
        </box>
      ) : null}
    </Sheet>
  );
}

/** The join sheet's link: as typed, refused before it was opened, or opened (`joins` says how). */
type Link =
  | { readonly kind: "drafted"; readonly link: string }
  | { readonly kind: "wrong"; readonly link: string; readonly failure: Failure }
  | { readonly kind: "opened"; readonly link: string; readonly text: string };

/**
 * Joining a space by an invite link someone sent: pasting it opens the link (`joins`), which
 * files the join and answers the invite's token; the invite's row then names who invited and
 * Enter runs the application's own join (`spaces.join`).
 */
export function Join(props: {
  onClose: () => void;
  onJoined: (id: Id<"spaces">) => void;
}): ReactNode {
  const [entry, setEntry] = useState<Link>({ kind: "drafted", link: "" });
  useSignal(joins.state);
  const opening = entry.kind === "opened" ? joins.of(entry.text) : undefined;
  const open = (link: string): void => {
    const invite = decodeInvite(link);
    if (invite === undefined) return setEntry({ kind: "wrong", link, failure: NOT_AN_INVITE });
    if (invite.kind === "cut")
      return setEntry({
        kind: "wrong",
        link,
        failure: saying("This link is missing its last part. Open the whole link you were sent."),
      });
    setEntry({ kind: "opened", link, text: invite.text });
    joins.open(invite.text);
  };
  useKeyboard((key) => {
    if (key.name === "escape") props.onClose();
  });
  if (opening?.kind === "opened")
    return <Invited token={opening.token} onClose={props.onClose} onJoined={props.onJoined} />;
  const failure =
    entry.kind === "wrong"
      ? entry.failure
      : opening?.kind === "failed"
        ? opening.failure
        : undefined;
  return (
    <Sheet
      title="Join a space"
      hints={[
        ["⏎", "open"],
        ["esc", "close"],
      ]}
    >
      <text fg={tone.muted}>Paste the invite link you were sent.</text>
      <input
        focused={opening?.kind !== "asked"}
        value={entry.link}
        placeholder="https://…/join#…"
        onInput={(link) => setEntry({ kind: "drafted", link })}
        onSubmit={open}
      />
      {opening?.kind === "asked" ? <Quiet>…</Quiet> : null}
      {failure === undefined ? null : <text fg={tone.refused}>{detail(failure)}</text>}
    </Sheet>
  );
}

function Invited(props: {
  token: string;
  onClose: () => void;
  onJoined: (id: Id<"spaces">) => void;
}): ReactNode {
  const answer = useQuery(api.invites.get, { token: props.token });
  const join = useMutation(api.spaces.join);
  const [attempt, setAttempt] = useState<Attempt>({ kind: "idle" });
  useKeyboard((key) => {
    if (key.name === "escape") return props.onClose();
    if (key.name !== "return" || answer === undefined || answer === null) return;
    if (attempt.kind === "asked") return;
    setAttempt({ kind: "asked" });
    join({ token: props.token }).then(props.onJoined, (error: unknown) =>
      setAttempt({ kind: "failed", failure: failures.joining(error) }),
    );
  });
  return (
    <Sheet
      title="Join a space"
      hints={[
        ["⏎", "join"],
        ["esc", "not now"],
      ]}
    >
      {answer === undefined ? (
        <Quiet>Waiting for the invite…</Quiet>
      ) : answer === null ? (
        <text fg={tone.refused}>{GONE}</text>
      ) : (
        <text>
          {answer.invite.name} invited you
          {answer.title === null ? "" : ` to ${answer.title}`}
          <span fg={tone.muted}> as {answer.invite.role}</span>
        </text>
      )}
      {attempt.kind === "asked" ? <Quiet>…</Quiet> : null}
      {attempt.kind === "failed" ? <text fg={tone.refused}>{detail(attempt.failure)}</text> : null}
    </Sheet>
  );
}

/** The code field's step: closed, typing, or sent. */
type Entry =
  | { readonly kind: "closed" }
  | { readonly kind: "drafted"; readonly text: string }
  | { readonly kind: "sent" };

/**
 * This machine's keys (docs/spec/sync/keys.yaml): locked, its request as a code the account's other
 * device scans, or a code typed here; unlocked, the account's devices, a new device's request
 * typed to add it (`a`), and the recovery code still to be written down. Either way `o` signs this
 * machine out.
 */
export function Devices(props: { onClose: () => void }): ReactNode {
  const { signOut } = useAuthActions();
  const keys = useQuery(state, {});
  const listed = useQuery(devices, {});
  const run = useMutation(unlock);
  const [entry, setEntry] = useState<Entry>({ kind: "closed" });
  const [refused, setRefused] = useState<string | null>(null);
  const lock = decodeLock(keys);
  // The recovery code this device's synced slot holds, used with one key
  // (docs/spec/sync/keys.yaml, Recovery).
  const saved = lock.kind === "locked" ? lock.recovery : null;
  useKeyboard((key) => {
    if (entry.kind === "drafted") {
      if (key.name === "escape") setEntry({ kind: "closed" });
      return;
    }
    if (key.name === "escape" || key.name === "q") return props.onClose();
    if (key.name === "o") return void signOut();
    if (key.name === "a" || key.name === "c") {
      setRefused(null);
      setEntry({ kind: "drafted", text: "" });
    }
    if (key.name === "r" && saved !== null) {
      setRefused(null);
      send(saved);
    }
  });
  const send = (text: string): void => {
    const value = decodeScanned(text)?.text ?? text.trim();
    if (value === "") return;
    setEntry({ kind: "sent" });
    run({ value }).then(
      () => setEntry({ kind: "closed" }),
      (error: unknown) => {
        setEntry({ kind: "closed" });
        setRefused(said(error));
      },
    );
  };
  const request = keys?.request ?? null;
  return (
    <Sheet
      title="Devices"
      hints={
        entry.kind === "drafted"
          ? [
              ["⏎", "send"],
              ["esc", "cancel"],
            ]
          : lock.kind === "locked"
            ? saved === null
              ? [
                  ["c", "type a code"],
                  ["o", "sign out"],
                  ["esc", "close"],
                ]
              : [
                  ["c", "type a code"],
                  ["r", "use saved recovery code"],
                  ["o", "sign out"],
                  ["esc", "close"],
                ]
            : [
                ["a", "add a device"],
                ["o", "sign out"],
                ["esc", "close"],
              ]
      }
    >
      {lock.kind === "unloaded" ? (
        <Quiet>…</Quiet>
      ) : lock.kind === "locked" ? (
        <box flexDirection="column" gap={1} flexShrink={0}>
          <text fg={tone.muted}>
            Sealed spaces open once a device that already opens them adds this one. Scan this there,
            under Settings › Add a device.
          </text>
          {request === null ? <Quiet>…</Quiet> : <Code text={request} />}
          {request === null ? null : (
            <text fg={tone.muted} wrapMode="char">
              {request}
            </text>
          )}
        </box>
      ) : (
        <box flexDirection="column" gap={1} flexShrink={0}>
          <box flexDirection="column" flexShrink={0}>
            {listed === undefined
              ? null
              : ordered(listed).map((device) => (
                  <text key={device.device}>
                    {" "}
                    {device.name}
                    {device.current ? <span fg={tone.muted}> (this one)</span> : null}
                  </text>
                ))}
          </box>
          {lock.recovery === null ? null : (
            <text>
              <span fg={tone.away}>Recovery code </span>
              {lock.recovery}
              <span fg={tone.muted}> · write it down</span>
            </text>
          )}
          <text fg={tone.muted}>Fingerprint {lock.fingerprint}</text>
        </box>
      )}
      {entry.kind === "drafted" ? (
        <input
          focused
          value={entry.text}
          placeholder={lock.kind === "locked" ? "link or recovery code" : "the new device's code"}
          onInput={(value) => setEntry({ kind: "drafted", text: value })}
          onSubmit={send}
        />
      ) : entry.kind === "sent" ? (
        <Quiet>…</Quiet>
      ) : null}
      {refused === null ? null : <text fg={tone.refused}>{refused}</text>}
    </Sheet>
  );
}
