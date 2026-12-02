import { useMutation, useQuery } from "convex/react";
import { useState, useSyncExternalStore } from "react";
import { StyleSheet, Text, View } from "react-native";

import { account, menus, navigator } from "./client";
import { device } from "./device";
import { saidOfCode } from "./failure";
import { Chevron } from "./host";
import { devices as deviceList, remove as removeDevice, state as keysState, unlock } from "./keys";
import { StatusPill, Unsent } from "./pill";
import { Code } from "./qr";
import { Scanner } from "./scanner";
import { Pushed } from "./screens";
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
import { Banner, Button, Group, IconButton, Loading, Prose, Row, Section } from "./ui";

import { decodeLock, decodeScanned, ordered } from "../../lib/devices";

/** Settings: who this device is signed in as, where its writes stand, and its devices. */
export function SettingsScreen({ screen }: { screen: string }) {
  const name = useSyncExternalStore(account.state.subscribe, account.state.get).name ?? "";
  return (
    <Pushed screen={screen} title="Settings">
      <Section title="Account" />
      <Group>
        <Row
          leading={<Avatar name={name} size={28} />}
          title={name}
          detail="Signed in on this device"
        />
        <Row
          glyph="devices"
          onPress={() => navigator.push({ kind: "devices" })}
          title="Devices"
          trailing={<Chevron />}
        />
      </Group>
      <Section title="Sync" />
      <View style={{ paddingHorizontal: space.lg, gap: space.xs }}>
        <StatusPill />
        <Unsent />
      </View>
      <Section title="" />
      <Group>
        <Row
          glyph="account"
          onPress={() =>
            menus.confirm(
              "Sign out?",
              "Writes this device has not sent stay on it and send when you sign in again.",
              "Sign out",
              () => account.signOut(),
            )
          }
          title="Sign out"
        />
      </Group>
    </Pushed>
  );
}

type Step = { kind: "idle" } | { kind: "busy" } | { kind: "failed"; message: string };

/**
 * Devices (§8.2): the account's devices by name, each removable; Add a device, which shows the
 * account's link code for a new device to scan and scans a new device's request; and the recovery
 * code, shown once until it is typed back.
 */
export function DevicesScreen({ screen }: { screen: string }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const keys = useQuery(keysState, {});
  const listed = useQuery(deviceList, {});
  const run = useMutation(unlock);
  const drop = useMutation(removeDevice);
  const lock = decodeLock(keys);
  const [adding, setAdding] = useState(false);
  const [scanning, setScanning] = useState(false);
  const [step, setStep] = useState<Step>({ kind: "idle" });
  const act = (work: Promise<unknown>, after?: () => void) => {
    setStep({ kind: "busy" });
    work.then(
      () => {
        setStep({ kind: "idle" });
        after?.();
      },
      (error: unknown) => setStep({ kind: "failed", message: saidOfCode(error) }),
    );
  };
  return (
    <Pushed screen={screen} title="Devices">
      {step.kind === "failed" ? (
        <View style={styles.pad}>
          <Banner
            action="Dismiss"
            message={step.message}
            onPress={() => setStep({ kind: "idle" })}
          />
        </View>
      ) : null}
      {lock.kind === "locked" ? (
        <View style={styles.pad}>
          <Banner message="This device is locked: one of your other devices adds it." />
        </View>
      ) : null}
      <Section title="Your devices" />
      {listed === undefined ? (
        <Loading />
      ) : (
        <Group>
          {ordered(listed).map((each) => (
            <Row
              detail={each.current ? "This device" : undefined}
              glyph="devices"
              key={each.device}
              title={each.name}
              trailing={
                each.current ? null : (
                  <IconButton
                    glyph="more"
                    label={`More for ${each.name}`}
                    onPress={() =>
                      menus.show(each.name, [
                        {
                          label: "Remove device",
                          destructive: true,
                          glyph: "trash",
                          run: () =>
                            menus.confirm(
                              `Remove ${each.name}?`,
                              "It loses the keys to your private spaces, and the next write seals under fresh ones.",
                              "Remove",
                              () => act(drop({ device: each.device })),
                            ),
                        },
                      ])
                    }
                  />
                )
              }
            />
          ))}
        </Group>
      )}
      {lock.kind === "unlocked" ? (
        <>
          <View style={styles.actions}>
            <Button
              glyph="showCode"
              kind={adding ? "secondary" : "primary"}
              label={adding ? "Hide code" : "Add a device"}
              onPress={() => setAdding(!adding)}
            />
          </View>
          {adding ? (
            <View style={styles.card}>
              {keys?.link === null || keys?.link === undefined ? (
                <Loading />
              ) : (
                <>
                  <Code value={keys.link} />
                  <Text selectable style={styles.code}>
                    {keys.link}
                  </Text>
                  <View style={styles.row}>
                    <Button
                      kind="secondary"
                      label="Copy"
                      onPress={() => device.copy(keys.link ?? "")}
                    />
                    <Button
                      glyph="scanCode"
                      kind="secondary"
                      label="Scan new device"
                      onPress={() => setScanning(true)}
                    />
                  </View>
                  <Prose center>On your new device, sign in and scan this.</Prose>
                </>
              )}
            </View>
          ) : null}
          {lock.recovery === null ? null : (
            <Recovery
              busy={step.kind === "busy"}
              code={lock.recovery}
              onConfirm={(typed) => act(run({ value: typed }))}
            />
          )}
          <Section title="This account’s fingerprint" />
          <View style={styles.pad}>
            <Text selectable style={styles.code}>
              {lock.fingerprint}
            </Text>
          </View>
        </>
      ) : null}
      {scanning ? (
        <Scanner
          hint="The new device shows it on its locked screen."
          onClose={() => setScanning(false)}
          onScanned={(text) => {
            setScanning(false);
            if (decodeScanned(text)?.kind === "fingerprint")
              setStep({
                kind: "failed",
                message: "That is a person’s code: scan the new device’s screen.",
              });
            else act(run({ value: text }), () => setAdding(false));
          }}
          title="Scan the new device"
        />
      ) : null}
      <View style={[styles.pad, styles.foot]}>
        <Prose>
          Each device holds its own keys. A device you add reads your private spaces; one you remove
          reads none written after.
        </Prose>
      </View>
      <View style={{ height: icon.xl }} />
      <View style={{ backgroundColor: colors.background.primary }} />
    </Pushed>
  );
}

/** The recovery code, shown once: written down, then typed back to confirm it (keys.yaml, Recovery). */
function Recovery({
  code,
  busy,
  onConfirm,
}: {
  code: string;
  busy: boolean;
  onConfirm: (typed: string) => void;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  return (
    <>
      <Section title="Recovery code" />
      <View style={[styles.card, { backgroundColor: colors.statusBackground.offline }]}>
        <Text selectable style={[styles.code, { color: colors.content.primary }]}>
          {code}
        </Text>
        <Prose center>
          If you lose every device, this code unlocks your account on a new one. Write it down
          somewhere safe: it is shown until you type it back.
        </Prose>
        <Button
          busy={busy}
          label="I wrote it down"
          onPress={() =>
            menus.ask({
              title: "Type your recovery code",
              placeholder: "XXXXXXX-XXXXXXX-XXXXXX-XXXXXX",
              action: "Confirm",
              answer: onConfirm,
            })
          }
        />
      </View>
    </>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    pad: { paddingHorizontal: space.lg },
    foot: { paddingTop: space.lg },
    actions: { paddingHorizontal: space.lg, paddingTop: space.lg },
    row: { flexDirection: "row", gap: space.sm },
    card: {
      marginHorizontal: space.lg,
      marginTop: space.md,
      padding: space.xl,
      gap: space.lg,
      alignItems: "center",
      backgroundColor: colors.background.secondary,
      borderRadius: radius.medium,
      borderCurve: "continuous",
    },
    code: {
      fontFamily: mono,
      fontSize: type.size.label,
      lineHeight: type.size.label * type.leading.body,
      color: colors.content.secondary,
      textAlign: "center",
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
