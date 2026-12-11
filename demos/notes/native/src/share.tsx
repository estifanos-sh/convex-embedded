import { api } from "$convex/_generated/api";
import type { Doc, Id } from "$convex/_generated/dataModel";
import { EmbeddedError } from "@estifanos-sh/convex-embedded/native";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { useState } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";

import { joinUrl, menus, navigator } from "./client";
import { decodeFailure, saying, unlocking, type Failure } from "./failure";
import { Icon } from "./icon";
import { invite as mint, state as keysState, unlock } from "./keys";
import { Person } from "./mark";
import { Code } from "./qr";
import { Scanner } from "./scanner";
import { Sheet } from "./screens";
import { useSpaceName } from "./space-name";
import { corner, ios, palettes, space, text, usePalette, useScheme, type Palette } from "./theme";
import { Banner, Button, Footnote, Group, Loading, Row, Section } from "./ui";
import { ago } from "./when";

import { decodeScanned } from "../../lib/devices";
import type { Space } from "../../lib/workspace";

type Role = "owner" | "editor" | "viewer";

type Linked = Doc<"invites">["role"];

/** The invite section's last mint: none, one asked and not yet answered, or its code shown. */
type Minted = { kind: "none" } | { kind: "asked" } | { kind: "shown"; link: string; role: Linked };

const ROLES: readonly Role[] = ["owner", "editor", "viewer"];

const LINKED: readonly Linked[] = ["editor", "viewer"];

function roleName(role: Role): string {
  return role === "owner" ? "Owner" : role === "editor" ? "Editor" : "Viewer";
}

/** A role a press opens a menu on: graphite with the platform's up-down or drop-down mark. */
function RoleMenu({ role, onPress, label }: { role: Role; onPress?: () => void; label: string }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  if (onPress === undefined)
    return <Text style={[ios ? text.body : text.subhead, styles.muted]}>{roleName(role)}</Text>;
  return (
    <Pressable
      accessibilityLabel={label}
      accessibilityRole="button"
      hitSlop={8}
      onPress={onPress}
      style={ios ? styles.roleIos : styles.roleChip}
    >
      <Text style={[ios ? text.body : text.button, ios ? styles.muted : styles.ink]}>
        {roleName(role)}
      </Text>
      <Icon
        color={ios ? colors.content.secondary : colors.content.primary}
        medium
        name={ios ? "updown" : "expand"}
        size={ios ? 12 : 18}
      />
    </Pressable>
  );
}

/**
 * Who a space is shared with (§8.2 Share, rooms.html Inviting): the members and a role menu on
 * each, an owner's invite links, and in a private space whether each person was verified in
 * person, by their code. iOS: a sheet with the space's name and Done. Android: a full-screen
 * dialog.
 */
export function ShareSheet({ screen, space }: { screen: string; space: Id<"spaces"> }) {
  const held = useQuery(api.spaces.get, { id: space });
  const listed = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: 64 });
  const entry = listed.results.find((each) => each.space._id === space);
  const members = usePaginatedQuery(api.members.list, { space }, { initialNumItems: 64 });
  const keys = useQuery(keysState, {});
  const update = useMutation(api.members.update);
  const remove = useMutation(api.members.remove);
  const [failure, setFailure] = useState<Failure | null>(null);
  const fail = (error: unknown) => setFailure(decodeFailure(error));
  const sealed = held?.space.kind === "private";
  const owner = held?.member.role === "owner";
  const unverified = new Set(keys?.kind === "unlocked" ? keys.unverified : []);
  const owners = members.results.filter((member) => member.role === "owner").length;
  return (
    <Sheet
      detents={[1]}
      done
      full
      screen={screen}
      title={entry === undefined ? "Share" : <Title space={entry} />}
    >
      {failure === null ? null : (
        <Banner action="Dismiss" failure={failure} onPress={() => setFailure(null)} />
      )}
      <Section title="Members" />
      {members.status === "LoadingFirstPage" ? (
        <Loading />
      ) : (
        <Group inset={44}>
          {members.results.map((member) => {
            const you = member.user === held?.member.user;
            const verified = !unverified.has(member.user);
            const change =
              owner && !you
                ? () =>
                    menus.show(member.name, [
                      ...ROLES.filter((each) => each !== member.role).map((each) => ({
                        label: roleName(each),
                        run: () => void update({ id: member._id, role: each }).catch(fail),
                      })),
                      {
                        label: "Remove from this space",
                        destructive: true,
                        run: () => void remove({ id: member._id }).catch(fail),
                      },
                    ])
                : you && owner && owners > 1
                  ? () =>
                      menus.show(undefined, [
                        {
                          label: "Leave this space",
                          destructive: true,
                          run: () => void remove({ id: member._id }).catch(fail),
                        },
                      ])
                  : undefined;
            return (
              <Row
                detail={
                  ios
                    ? sealed && !you
                      ? verified
                        ? "Verified in person"
                        : "Not verified yet"
                      : undefined
                    : `${roleName(member.role)}${sealed && !you ? (verified ? ". Verified in person" : ". Not verified yet") : ""}`
                }
                key={member._id}
                leading={<Person name={member.name} size={ios ? 32 : 40} user={member.user} />}
                title={you ? "You" : member.name}
                trailing={
                  ios || (owner && !you) ? (
                    <RoleMenu
                      label={`${member.name}, ${roleName(member.role)}`}
                      onPress={change}
                      role={member.role}
                    />
                  ) : null
                }
              />
            );
          })}
        </Group>
      )}
      {sealed ? (
        <Footnote>These pages are sealed: they open only on members’ own devices.</Footnote>
      ) : null}
      {owner ? <Links onFailed={setFailure} space={space} /> : null}
      {sealed ? (
        <>
          <Section title="Verify in person" />
          <Verify fingerprint={keys?.fingerprint ?? null} onFailed={setFailure} />
          <Footnote>
            Each of you scans the other’s code in person, so you know their devices are theirs and a
            key changed behind them shows here.
          </Footnote>
        </>
      ) : null}
      {entry === undefined ? null : <Ending onFailed={fail} space={entry} />}
    </Sheet>
  );
}

/**
 * The foot of Share: Delete space for an owner, Leave space for anyone else, each asking first
 * with the space's name, as the Swift and web apps do. Either way the screens over it close.
 */
function Ending({ space: entry, onFailed }: { space: Space; onFailed: (error: unknown) => void }) {
  const styles = sheets[useScheme()];
  const name = useSpaceName(entry) ?? "this space";
  const remove = useMutation(api.spaces.remove);
  const leave = useMutation(api.members.remove);
  const owner = entry.member.role === "owner";
  const end = () =>
    menus.confirm(
      owner ? `Delete ${name}?` : `Leave ${name}?`,
      owner
        ? "Its pages, comments and files are deleted for everyone in it, right away. This can’t be undone."
        : "Its pages leave your devices, and you stop getting its changes. An owner can invite you back.",
      owner ? "Delete space" : "Leave space",
      () => {
        navigator.reset([]);
        (owner ? remove({ id: entry.space._id }) : leave({ id: entry.member._id })).catch(onFailed);
      },
    );
  return (
    <View style={styles.ending}>
      <Group>
        <Row destructive onPress={end} title={owner ? "Delete space" : "Leave space"} />
      </Group>
    </View>
  );
}

/** A refusal of an invite link as the person reads it. */
function refusal(error: unknown): Failure {
  if (!(error instanceof EmbeddedError)) return decodeFailure(error);
  switch (error.code) {
    case "EMBEDDED_UNHELD":
      return saying("You’re offline. Share a link once you’re back online.");
    case "EMBEDDED_INVALID_ARGUMENT":
      return saying(
        "This space has no keys of its own yet, so it can’t take an invite link. Spaces you make with New space can.",
      );
    default:
      return decodeFailure(error);
  }
}

/**
 * The invite section: the role whoever opens the link joins as, one button that hands a fresh link
 * to the platform's share sheet (the package presents it) and then shows the `link` the mint
 * answers as a code to scan, and the links nobody has joined by yet, each of which turns off. The
 * app's row of a link is keyed by the token the mint answers, which the joiner's `keys.unlock` of
 * the link answers too (docs/spec/sync/keys.yaml, Invited).
 */
function Links({ space, onFailed }: { space: Id<"spaces">; onFailed: (failure: Failure) => void }) {
  const styles = sheets[useScheme()];
  const open = usePaginatedQuery(api.invites.list, { space }, { initialNumItems: 16 });
  const share = useMutation(mint);
  const create = useMutation(api.invites.create);
  const remove = useMutation(api.invites.remove);
  const [role, setRole] = useState<Linked>("editor");
  const [minted, setMinted] = useState<Minted>({ kind: "none" });
  const send = () => {
    setMinted({ kind: "asked" });
    share({ audience: space, url: joinUrl })
      .then(async ({ token, link }) => {
        await create({ space, token, role });
        setMinted({ kind: "shown", link, role });
      })
      .catch((error: unknown) => {
        setMinted({ kind: "none" });
        onFailed(refusal(error));
      });
  };
  const now = Date.now();
  return (
    <>
      <Section title="Invite with a link" />
      <Group>
        <Row
          title="Anyone with the link joins as"
          trailing={
            <RoleMenu
              label={`Joins as ${roleName(role)}`}
              onPress={() =>
                menus.show(
                  "Joins as",
                  LINKED.map((each) => ({ label: roleName(each), run: () => setRole(each) })),
                )
              }
              role={role}
            />
          }
        />
      </Group>
      <Footnote>Editors write pages. Viewers read them.</Footnote>
      <View style={styles.share}>
        <Button busy={minted.kind === "asked"} glyph="share" label="Share link" onPress={send} />
      </View>
      <Footnote>
        {ios
          ? "Share opens AirDrop and Messages. Each link adds one person. Turn a link off to stop anyone joining with it."
          : "Share link opens Nearby Share and your messaging apps. Each link adds one person. Turn a link off to stop anyone joining with it."}
      </Footnote>
      {minted.kind === "shown" ? (
        <>
          <Section title="Scan to join" />
          <View style={styles.mine}>
            <Code size={208} value={minted.link} />
          </View>
          <Footnote>
            {`Someone beside you can scan this with their camera to join as ${roleName(minted.role)}. It’s the link you just shared, so it adds one person too.`}
          </Footnote>
        </>
      ) : null}
      {open.results.length === 0 ? null : (
        <>
          <Section title="Open links" />
          <Group>
            {open.results.map((each) => (
              <Row
                detail={`Made ${ago(each._creationTime, now)}`}
                key={each._id}
                title={`Joins as ${roleName(each.role)}`}
                trailing={
                  <Pressable
                    accessibilityRole="button"
                    hitSlop={8}
                    onPress={() =>
                      void remove({ id: each._id }).catch((error: unknown) =>
                        onFailed(decodeFailure(error)),
                      )
                    }
                  >
                    <Text style={[ios ? text.body : text.button, styles.ink]}>Turn off</Text>
                  </Pressable>
                }
              />
            ))}
          </Group>
        </>
      )}
    </>
  );
}

function Title({ space }: { space: Parameters<typeof useSpaceName>[0] }) {
  return <>{useSpaceName(space) ?? ""}</>;
}

/** Why a scanned text cannot verify a person, or `null` when it is a person's code. */
function refused(read: string): string | null {
  return decodeScanned(read)?.kind === "fingerprint"
    ? null
    : "That isn’t a person’s code. Scan the one under Verify in person on their device.";
}

/**
 * Verify in person: this account's code as a QR and its 40 digits, and a scan or typing of the
 * other person's; reading theirs trusts their account (docs/spec/sync/keys.yaml, Trusted).
 */
function Verify({
  fingerprint,
  onFailed,
}: {
  fingerprint: string | null;
  onFailed: (failure: Failure) => void;
}) {
  const styles = sheets[useScheme()];
  const run = useMutation(unlock);
  const [showing, setShowing] = useState(false);
  const [check, setCheck] = useState<
    { kind: "idle" } | { kind: "scanner" } | { kind: "checked" } | { kind: "verified" }
  >({ kind: "idle" });
  const pin = (read: string) => {
    if (check.kind === "checked") return;
    const wrong = refused(read);
    if (wrong !== null) {
      setCheck({ kind: "idle" });
      return onFailed(saying(wrong));
    }
    setCheck({ kind: "checked" });
    run({ value: read }).then(
      () => setCheck({ kind: "verified" }),
      (error: unknown) => {
        setCheck({ kind: "idle" });
        onFailed(unlocking(error));
      },
    );
  };
  return (
    <>
      <Group>
        <Row
          chevron
          onPress={() => setShowing(!showing)}
          title={showing ? "Hide my code" : "Show my code"}
        />
        <Row
          chevron
          detail={
            check.kind === "verified"
              ? "Verified."
              : check.kind === "checked"
                ? "Checking."
                : undefined
          }
          onPress={() => {
            if (check.kind !== "checked") setCheck({ kind: "scanner" });
          }}
          title="Scan their code"
        />
        <Row
          chevron
          onPress={() =>
            menus.ask({
              title: "Their code",
              message: "The 40 digits under their code.",
              placeholder: "00000 00000 …",
              action: "Verify",
              answer: pin,
            })
          }
          title="Type their code"
        />
      </Group>
      {showing ? (
        fingerprint === null ? (
          <Loading />
        ) : (
          <View style={styles.mine}>
            <Code size={208} value={fingerprint} />
            <Text selectable style={[text.subhead, styles.digits]}>
              {fingerprint}
            </Text>
          </View>
        )
      ) : null}
      {check.kind === "scanner" ? (
        <Scanner
          hint="Their code is under Share, Verify in person, on their device."
          onClose={() => setCheck({ kind: "idle" })}
          onScanned={pin}
          title="Scan their code"
        />
      ) : null}
    </>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    ink: { color: colors.content.primary },
    muted: { color: colors.content.secondary },
    share: { marginHorizontal: ios ? space.lg : space.xl, marginTop: space.md },
    ending: { marginTop: space.xxl },
    roleIos: { flexDirection: "row", alignItems: "center", gap: 4 },
    roleChip: {
      height: 32,
      paddingLeft: space.md,
      paddingRight: space.sm,
      flexDirection: "row",
      alignItems: "center",
      gap: 4,
      borderRadius: 8,
      borderWidth: 1,
      borderColor: colors.line.emphasis,
    },
    mine: {
      marginHorizontal: space.lg,
      marginTop: space.md,
      padding: space.xl,
      gap: space.md,
      alignItems: "center",
      backgroundColor: colors.background.secondary,
      borderRadius: corner.card,
      borderCurve: "continuous",
    },
    digits: {
      maxWidth: 240,
      color: colors.content.secondary,
      textAlign: "center",
      fontVariant: ["tabular-nums"],
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
