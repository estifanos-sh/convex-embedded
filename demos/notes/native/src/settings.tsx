import { api } from "$convex/_generated/api";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { Fragment, useState, useSyncExternalStore } from "react";
import { StyleSheet, Text, View } from "react-native";

import { account, menus, navigator, failures } from "./client";
import { device } from "./device";
import { saying, type Failure } from "../../lib/failure";
import { devices as deviceList, remove as removeDevice, state as keysState, unlock } from "./keys";
import { thisDevice } from "./locked";
import { DeviceMark, Person } from "./mark";
import { Code } from "./qr";
import { Scanner } from "./scanner";
import { Pushed, Sheet } from "./screens";
import { spaceTitle } from "./commands";
import { edits, explain, sentence, useStanding, type Stance } from "./stance";
import { corner, ios, palettes, space, text, usePalette, useScheme, type Palette } from "./theme";
import { Banner, Button, Footnote, Gap, Group, Loading, Prose, Row } from "./ui";

import { decodeLock, decodeScanned, ordered } from "../../lib/devices";
import type { Space } from "../../lib/workspace";

/** The size of a mark in the devices list: the two-ring form. */
const LISTED = 28;

function useName(): string {
  return useSyncExternalStore(account.state.subscribe, () => account.name);
}

/** Where sync stands, in one word or two, as the Settings row's title. */
function standingWord(state: Stance): string {
  switch (state.kind) {
    case "synced":
      return "Up to date";
    case "unsettled":
      return "Sending";
    case "unsigned":
      return "Waiting to sign in";
    case "dialed":
      return "Connecting";
    case "offline":
      return "Offline";
    case "stopped":
      return "Stopped";
    case "outdated":
      return "Needs an update";
  }
}

/** Settings: who this device is signed in as, which opens the account's devices; Trash; where its writes stand. */
export function SettingsScreen({ screen }: { screen: string }) {
  const name = useName();
  const state = useStanding();
  const lock = decodeLock(useQuery(keysState, {}));
  const line = sentence(state);
  return (
    <Pushed screen={screen} title="Settings">
      <Group inset={44}>
        <Row
          chevron
          detail={
            lock.kind === "locked" ? "This device isn’t added yet" : "Signed in on this device"
          }
          leading={<Person name={name} size={32} />}
          onPress={() => navigator.push({ kind: "devices" })}
          title={name}
        />
      </Group>
      <Gap />
      <Group>
        <Row chevron onPress={() => navigator.push({ kind: "trash" })} title="Trash" />
      </Group>
      <Gap />
      <Group>
        <Row
          onPress={state.kind === "stopped" ? () => explain(state) : undefined}
          title="Sync"
          value={standingWord(state)}
        />
      </Group>
      {line === null ? null : <Footnote>{line}</Footnote>}
      <Gap />
      <Group>
        <Row
          onPress={() =>
            menus.confirm(
              "Sign out?",
              "Edits this device has not sent stay on it, and send when you sign in again.",
              "Sign out",
              () => {
                navigator.reset([]);
                account.signOut();
              },
            )
          }
          destructive
          title="Sign out"
        />
      </Group>
    </Pushed>
  );
}

type Step = { kind: "idle" } | { kind: "busy" } | { kind: "failed"; failure: Failure };

/**
 * Devices (§8.2): the account's devices, each under its mark, this one first with what it still
 * has to send; then Add a device and, until it is written down, the recovery code.
 */
export function DevicesScreen({ screen }: { screen: string }) {
  const keys = useQuery(keysState, {});
  const listed = useQuery(deviceList, {});
  const drop = useMutation(removeDevice);
  const state = useStanding();
  const lock = decodeLock(keys);
  const [failure, setFailure] = useState<Failure | null>(null);
  const waiting =
    (state.kind === "unsettled" || state.kind === "offline" || state.kind === "stopped") &&
    state.unsent > 0
      ? state.unsent
      : null;
  return (
    <Pushed
      screen={screen}
      subtitle={
        lock.kind === "locked" ? "This device isn’t added yet." : (sentence(state) ?? undefined)
      }
      title="Devices"
    >
      {failure === null ? null : (
        <Banner action="Dismiss" failure={failure} onPress={() => setFailure(null)} />
      )}
      {listed === undefined ? (
        <Loading />
      ) : (
        <Group inset={LISTED + 12}>
          {ordered(listed).map((each) => (
            <Row
              detail={
                each.current
                  ? waiting === null
                    ? "This device"
                    : `${edits(waiting)} waiting to send`
                  : undefined
              }
              key={each.device}
              leading={<DeviceMark of={each.device} size={LISTED} />}
              onPress={
                each.current
                  ? undefined
                  : () =>
                      menus.show(each.name, [
                        {
                          label: `Remove ${each.name}`,
                          destructive: true,
                          run: () =>
                            menus.confirm(
                              `Remove ${each.name}?`,
                              "It can no longer open your sealed spaces, and nothing written after reaches it.",
                              "Remove",
                              () =>
                                void drop({ device: each.device }).catch((error: unknown) =>
                                  setFailure(failures.unlocking(error)),
                                ),
                            ),
                        },
                      ])
              }
              title={each.current ? `This ${thisDevice}` : each.name}
            />
          ))}
        </Group>
      )}
      {lock.kind === "locked" ? (
        <>
          <View style={{ height: space.xxl }} />
          <Group>
            <Row
              chevron
              onPress={() => navigator.push({ kind: "unlock" })}
              title={`Add this ${thisDevice}`}
            />
          </Group>
        </>
      ) : null}
      {lock.kind === "unlocked" ? (
        <>
          <View style={{ height: space.xxl }} />
          <Group>
            <Row chevron onPress={() => navigator.push({ kind: "add" })} title="Add a device" />
            {lock.recovery === null ? null : (
              <Row
                chevron
                onPress={() => navigator.push({ kind: "recovery" })}
                title="Recovery code"
              />
            )}
          </Group>
        </>
      ) : null}
      <Footnote>A device can open your sealed spaces only after one of these adds it.</Footnote>
    </Pushed>
  );
}

/**
 * Add a device: the camera reads the new device's code, and the approval sheet shows its mark to
 * compare. A device that cannot show a code scans this one's link code instead.
 */
export function AddScreen({ screen }: { screen: string }) {
  const styles = sheets[useScheme()];
  const name = useName();
  const keys = useQuery(keysState, {});
  const [mode, setMode] = useState<
    | { readonly kind: "idle" }
    | { readonly kind: "showing" }
    | { readonly kind: "scanning" }
    | { readonly kind: "refused"; readonly failure: Failure }
  >({ kind: "idle" });
  return (
    <Pushed screen={screen} title="Add a device">
      <View style={styles.pad}>
        <Text style={[text.prose, styles.muted]}>
          On the new device, open the app and sign in as {name}. It shows a code with its mark in
          the middle: scan it with Scan its code. If this device has no camera, choose Show a code
          instead and scan that with the new device.
        </Text>
      </View>
      {mode.kind === "refused" ? (
        <Banner action="Dismiss" failure={mode.failure} onPress={() => setMode({ kind: "idle" })} />
      ) : null}
      <View style={styles.actions}>
        <Button
          glyph="scanCode"
          label="Scan its code"
          onPress={() => setMode({ kind: "scanning" })}
        />
        <Button
          kind={ios ? "plain" : "secondary"}
          label={mode.kind === "showing" ? "Hide this device’s code" : "Show a code instead"}
          onPress={() => setMode(mode.kind === "showing" ? { kind: "idle" } : { kind: "showing" })}
        />
      </View>
      {mode.kind !== "showing" ? null : keys?.link === null || keys?.link === undefined ? (
        <Loading />
      ) : (
        <View style={styles.link}>
          <Code value={keys.link} size={232} />
          <Prose center>
            On the new device, signed in as {name}, choose Scan a code instead and scan this.
          </Prose>
          <Button
            glyph="copy"
            kind="plain"
            label="Copy the code"
            onPress={() => device.copy(keys.link ?? "")}
          />
        </View>
      )}
      {mode.kind === "scanning" ? (
        <Scanner
          hint="The new device shows it when you sign in."
          onClose={() => setMode({ kind: "idle" })}
          onScanned={(read) => {
            if (decodeScanned(read)?.kind === "fingerprint")
              setMode({
                kind: "refused",
                failure: saying(
                  "That code is a person’s, from Share. Scan the code on the new device.",
                ),
              });
            else {
              setMode({ kind: "idle" });
              navigator.push({ kind: "approve", request: read });
            }
          }}
          title="Scan the new device"
        />
      ) : null}
    </Pushed>
  );
}

/**
 * The approval (docs/spec/sync/keys.yaml, Approved): the new device's mark, read from the key in
 * its code, to compare with the one on its screen, what adding it gives it, and one action.
 */
export function ApproveSheet({ screen, request }: { screen: string; request: string }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const run = useMutation(unlock);
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: 64 });
  const [step, setStep] = useState<Step>({ kind: "idle" });
  const sealed = spaces.results.some((each) => each.space.kind === "private");
  const count = spaces.results.length;
  const close = () => {
    const add = navigator.screens.get().find((each) => each.route.kind === "add");
    navigator.dismissed(add?.key ?? screen);
  };
  const add = () => {
    setStep({ kind: "busy" });
    run({ value: request }).then(close, (error: unknown) =>
      setStep({ kind: "failed", failure: failures.unlocking(error) }),
    );
  };
  return (
    <Sheet detents={[0.72, 1]} screen={screen}>
      <View style={styles.approveHead}>
        <DeviceMark of={request} size={48} surface={colors.background.tertiary} />
        <Text accessibilityRole="header" style={[text.title, styles.ink, styles.approveTitle]}>
          Add the new device?
        </Text>
        <Text style={[text.subhead, styles.muted]}>
          Check that this mark matches the one on its screen.
        </Text>
      </View>
      {spaces.status === "LoadingFirstPage" ? (
        <Loading />
      ) : (
        <Group>
          <Row
            detail={
              <>
                {spaces.results.map((each, at) => (
                  <Fragment key={each.space._id}>
                    {at === 0 ? "" : at === count - 1 ? " and " : ", "}
                    <Named space={each} />
                  </Fragment>
                ))}
              </>
            }
            title={count === 1 ? "Reads your one space" : `Reads all ${count} spaces`}
          />
          {sealed ? (
            <Row detail="The key stays on your devices." title="Opens sealed notes" />
          ) : null}
        </Group>
      )}
      {step.kind === "failed" ? <Banner failure={step.failure} /> : null}
      <View style={styles.approveActions}>
        <Button busy={step.kind === "busy"} label="Add" onPress={add} />
        <Button
          kind={ios ? "plain" : "secondary"}
          label={ios ? "Not Now" : "Not now"}
          onPress={() => navigator.dismissed(screen)}
        />
      </View>
    </Sheet>
  );
}

function Named({ space }: { space: Space }) {
  return <>{spaceTitle(space) ?? ""}</>;
}

/**
 * The recovery code, shown once: written down, then typed back to confirm it
 * (docs/spec/sync/keys.yaml, Recovery).
 */
export function RecoveryScreen({ screen }: { screen: string }) {
  const styles = sheets[useScheme()];
  const keys = useQuery(keysState, {});
  const run = useMutation(unlock);
  const lock = decodeLock(keys);
  const [step, setStep] = useState<Step>({ kind: "idle" });
  const code = lock.kind === "unlocked" ? lock.recovery : null;
  const confirm = (typed: string) => {
    setStep({ kind: "busy" });
    run({ value: typed }).then(
      () => navigator.dismissed(screen),
      (error: unknown) => setStep({ kind: "failed", failure: failures.unlocking(error) }),
    );
  };
  return (
    <Pushed screen={screen} title="Recovery code">
      <View style={styles.pad}>
        <Text style={[text.prose, styles.muted]}>
          If you lose every device, this code adds a new one. Write it down and keep it somewhere
          safe. It shows here until you type it back.
        </Text>
      </View>
      {code === null ? (
        lock.kind === "unloaded" ? (
          <Loading />
        ) : (
          <Footnote>You typed it back, so it no longer shows here.</Footnote>
        )
      ) : (
        <>
          <View style={styles.recovery}>
            <Text selectable style={[styles.code, styles.ink]}>
              {code}
            </Text>
          </View>
          {step.kind === "failed" ? <Banner failure={step.failure} /> : null}
          <View style={styles.actions}>
            <Button
              busy={step.kind === "busy"}
              label="I wrote it down"
              onPress={() =>
                menus.ask({
                  title: "Type your recovery code",
                  message: "To be sure it was written down right.",
                  placeholder: "XXXXXXX-XXXXXXX-XXXXXX-XXXXXX",
                  action: "Confirm",
                  answer: confirm,
                })
              }
            />
          </View>
        </>
      )}
    </Pushed>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    ink: { color: colors.content.primary },
    muted: { color: colors.content.secondary },
    pad: { paddingHorizontal: space.xl, paddingBottom: space.sm },
    actions: { paddingHorizontal: space.lg, paddingTop: space.lg, gap: space.xs },
    link: {
      marginHorizontal: space.lg,
      marginTop: space.md,
      padding: space.xl,
      gap: space.md,
      alignItems: "center",
      backgroundColor: colors.background.secondary,
      borderRadius: corner.card,
      borderCurve: "continuous",
    },
    approveHead: { paddingHorizontal: space.xxl, paddingTop: space.xxl, paddingBottom: space.lg },
    approveTitle: { marginTop: space.lg },
    approveActions: { paddingHorizontal: space.lg, paddingTop: space.xl, gap: space.xs },
    recovery: {
      marginHorizontal: space.lg,
      marginTop: space.md,
      paddingVertical: space.xl,
      paddingHorizontal: space.lg,
      backgroundColor: colors.background.secondary,
      borderRadius: corner.card,
      borderCurve: "continuous",
    },
    code: {
      fontSize: 22,
      lineHeight: 30,
      fontWeight: "600",
      letterSpacing: 1,
      textAlign: "center",
      fontVariant: ["tabular-nums"],
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
