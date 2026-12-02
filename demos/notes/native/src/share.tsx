import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { useState, useSyncExternalStore } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";

import { account, menus } from "./client";
import { said, saidOfCode } from "./failure";
import { Icon } from "./icon";
import { state as keysState, unlock } from "./keys";
import { Code } from "./qr";
import { Scanner } from "./scanner";
import { Sheet } from "./screens";
import { Avatar } from "./sidebar";
import {
  icon,
  mono,
  palettes,
  radius,
  space,
  type,
  usePalette,
  useScheme,
  type Palette,
} from "./theme";
import { Banner, Button, Chip, Field, Group, Loading, Prose, Row, Section } from "./ui";

import { decodeScanned } from "../../lib/devices";

type Role = "owner" | "editor" | "viewer";

const ROLES: readonly Role[] = ["owner", "editor", "viewer"];

function roleName(role: Role): string {
  return role === "owner" ? "Owner" : role === "editor" ? "Editor" : "Viewer";
}

/**
 * Who a space is shared with (§8.2 Share): invite by name with a role, each member's role, and in
 * a private space whether each person was verified in person, by their fingerprint's QR.
 */
export function ShareSheet({ screen, space }: { screen: string; space: Id<"spaces"> }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const held = useQuery(api.spaces.get, { id: space });
  const home = held?.space.home;
  const homeRead = useQuery(api.pages.get, home === undefined ? "skip" : { id: home });
  const members = usePaginatedQuery(api.members.list, { space }, { initialNumItems: 64 });
  const keys = useQuery(keysState, {});
  const invite = useMutation(api.members.create);
  const update = useMutation(api.members.update);
  const remove = useMutation(api.members.remove);
  const pin = useMutation(unlock);
  const me = useSyncExternalStore(account.state.subscribe, account.state.get).name ?? "";
  const [name, setName] = useState("");
  const [role, setRole] = useState<Role>("editor");
  const [failure, setFailure] = useState<string | null>(null);
  const [verifying, setVerifying] = useState(false);
  const fail = (error: unknown) => setFailure(said(error));
  const sealed = held?.space.kind === "private";
  const owner = held?.member.role === "owner";
  const title =
    homeRead === undefined || homeRead === null
      ? ""
      : (homeRead.page.sealed ?? homeRead.page.title);
  const unverified = new Set(keys?.kind === "unlocked" ? keys.unverified : []);
  const send = () => {
    const shown = name.trim();
    if (shown === "") return;
    setName("");
    invite({ space, name: shown, role }).catch(fail);
  };
  return (
    <Sheet
      screen={screen}
      title={`Share ${title || "space"}`}
      trailing={sealed ? <Icon color={colors.status.sealed} name="locked" size={icon.md} /> : null}
    >
      {failure === null ? null : (
        <View style={styles.pad}>
          <Banner action="Dismiss" message={failure} onPress={() => setFailure(null)} />
        </View>
      )}
      {owner ? (
        <View style={styles.invite}>
          <Field
            autoCapitalize="words"
            autoCorrect={false}
            onChangeText={setName}
            onSubmitEditing={send}
            placeholder="Invite by name"
            returnKeyType="send"
            style={styles.field}
            value={name}
          />
          <Pressable
            accessibilityLabel={`Role: ${roleName(role)}`}
            accessibilityRole="button"
            onPress={() =>
              menus.show(
                "Role",
                ROLES.map((each) => ({ label: roleName(each), run: () => setRole(each) })),
              )
            }
            style={styles.role}
          >
            <Text style={styles.roleText}>{roleName(role)}</Text>
          </Pressable>
          <Button disabled={name.trim() === ""} glyph="invite" label="Invite" onPress={send} />
        </View>
      ) : null}
      <Section title="Members" />
      {members.status === "LoadingFirstPage" ? (
        <Loading />
      ) : (
        <Group>
          {members.results.map((member) => {
            const you = member.name.toLowerCase() === me.toLowerCase();
            const verified = !unverified.has(member.user);
            return (
              <Row
                detail={roleName(member.role)}
                key={member._id}
                leading={<Avatar name={member.name} size={28} />}
                onPress={
                  owner
                    ? () =>
                        menus.show(member.name, [
                          ...ROLES.filter((each) => each !== member.role).map((each) => ({
                            label: `Make ${roleName(each).toLowerCase()}`,
                            run: () => void update({ id: member._id, role: each }).catch(fail),
                          })),
                          {
                            label: you ? "Leave space" : "Remove from space",
                            destructive: true,
                            run: () => void remove({ id: member._id }).catch(fail),
                          },
                        ])
                    : undefined
                }
                title={you ? `${member.name} (you)` : member.name}
                trailing={
                  sealed && !you ? (
                    verified ? (
                      <Chip
                        color={colors.status.synced}
                        fill={colors.background.success}
                        glyph="verified"
                        label="Verified"
                      />
                    ) : (
                      <Chip
                        color={colors.content.accent}
                        fill={colors.background.selected}
                        glyph="verified"
                        label="Verify"
                        onPress={() => setVerifying(true)}
                      />
                    )
                  ) : null
                }
              />
            );
          })}
        </Group>
      )}
      {sealed ? (
        <>
          <Section title="Verify in person" />
          <Verify fingerprint={keys?.fingerprint ?? null} onFailed={setFailure} />
          <View style={styles.pad}>
            <Prose>
              A private space is end-to-end encrypted: only its members’ devices read its pages.
              Each of you scans the other’s code before an invite, so nobody else can join in your
              place.
            </Prose>
          </View>
        </>
      ) : null}
      {verifying ? (
        <Scanner
          hint="Their code is under Share, Verify in person, on their device."
          onClose={() => setVerifying(false)}
          onScanned={(text) => {
            setVerifying(false);
            const wrong = refused(text);
            if (wrong === null)
              pin({ value: text }).catch((error: unknown) => setFailure(saidOfCode(error)));
            else setFailure(wrong);
          }}
          title="Scan their code"
        />
      ) : null}
    </Sheet>
  );
}

/** Why a scanned text cannot verify a person, or `null` when it is a fingerprint. */
function refused(text: string): string | null {
  return decodeScanned(text)?.kind === "fingerprint"
    ? null
    : "That is not a person’s code: scan the one under Verify in person on their device.";
}

/**
 * The Verify card: this account's fingerprint as a QR and its 40 digits, and a scan of the other
 * person's; scanning pins their account (docs/spec/sync/keys.yaml, Trusted).
 */
function Verify({
  fingerprint,
  onFailed,
}: {
  fingerprint: string | null;
  onFailed: (message: string) => void;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const run = useMutation(unlock);
  const [segment, setSegment] = useState<"mine" | "scan">("mine");
  const [scanning, setScanning] = useState(false);
  const [done, setDone] = useState(false);
  const pin = (text: string) => {
    setScanning(false);
    const wrong = refused(text);
    if (wrong !== null) return onFailed(wrong);
    run({ value: text }).then(
      () => setDone(true),
      (error: unknown) => onFailed(saidOfCode(error)),
    );
  };
  return (
    <View style={styles.card}>
      <View style={styles.segments}>
        {(["mine", "scan"] as const).map((each) => (
          <Pressable
            accessibilityRole="tab"
            accessibilityState={{ selected: segment === each }}
            key={each}
            onPress={() => setSegment(each)}
            style={[styles.segment, segment === each && styles.segmentOn]}
          >
            <Text style={[styles.segmentText, segment === each && styles.segmentTextOn]}>
              {each === "mine" ? "My code" : "Scan"}
            </Text>
          </Pressable>
        ))}
      </View>
      {segment === "mine" ? (
        fingerprint === null ? (
          <Loading />
        ) : (
          <>
            <Code value={fingerprint} />
            <Text selectable style={styles.digits}>
              {fingerprint}
            </Text>
          </>
        )
      ) : (
        <>
          {done ? (
            <Chip
              color={colors.status.synced}
              fill={colors.background.success}
              glyph="verified"
              label="Verified"
            />
          ) : null}
          <Button glyph="scanCode" label="Scan their code" onPress={() => setScanning(true)} />
          <Button
            kind="secondary"
            label="Type their code"
            onPress={() =>
              menus.ask({
                title: "Their code",
                message: "The 40 digits under their QR.",
                placeholder: "00000 00000 …",
                action: "Verify",
                answer: pin,
              })
            }
          />
        </>
      )}
      {scanning ? (
        <Scanner
          hint="Their code is under Share, Verify in person, on their device."
          onClose={() => setScanning(false)}
          onScanned={pin}
          title="Scan their code"
        />
      ) : null}
    </View>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    pad: { paddingHorizontal: space.xl },
    invite: {
      flexDirection: "row",
      alignItems: "center",
      gap: space.sm,
      paddingHorizontal: space.xl,
    },
    field: { flex: 1 },
    role: {
      minHeight: 44,
      paddingHorizontal: space.md,
      justifyContent: "center",
      borderRadius: radius.small,
      backgroundColor: colors.background.inset,
    },
    roleText: {
      fontFamily: type.family,
      fontSize: type.size.label,
      fontWeight: "500",
      color: colors.content.primary,
    },
    card: {
      marginHorizontal: space.lg,
      padding: space.lg,
      gap: space.md,
      alignItems: "center",
      backgroundColor: colors.background.primary,
      borderRadius: radius.medium,
      borderCurve: "continuous",
    },
    segments: {
      flexDirection: "row",
      alignSelf: "stretch",
      padding: 2,
      borderRadius: radius.small,
      backgroundColor: colors.background.inset,
    },
    segment: {
      flex: 1,
      minHeight: 32,
      alignItems: "center",
      justifyContent: "center",
      borderRadius: 6,
    },
    segmentOn: { backgroundColor: colors.background.secondary },
    segmentText: {
      fontFamily: type.family,
      fontSize: type.size.label,
      fontWeight: "500",
      color: colors.content.secondary,
    },
    segmentTextOn: { color: colors.content.primary },
    digits: {
      maxWidth: 240,
      fontFamily: mono,
      fontSize: type.size.label,
      lineHeight: type.size.label * type.leading.body,
      color: colors.content.secondary,
      textAlign: "center",
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
