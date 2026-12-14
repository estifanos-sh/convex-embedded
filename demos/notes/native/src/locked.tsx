import { useMutation, useQuery } from "convex/react";
import { useState } from "react";
import { Platform, Pressable, ScrollView, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { ScreenStackItem } from "react-native-screens";

import { menus, navigator, failures } from "./client";
import { type Failure } from "../../lib/failure";
import { decodeRequest, state, unlock } from "./keys";
import { DeviceMark } from "./mark";
import { Code } from "./qr";
import { Scanner } from "./scanner";
import { ios, palettes, space, text, useScheme, type Palette } from "./theme";
import { Banner, Button } from "./ui";

/** What this device is called in a sentence: "iPhone", "iPad", "phone". */
export const thisDevice = Platform.OS === "ios" ? (Platform.isPad ? "iPad" : "iPhone") : "phone";

type Step =
  | { kind: "idle" }
  | { kind: "scanning" }
  | { kind: "busy" }
  | { kind: "failed"; failure: Failure };

/**
 * A signed-in device whose account already has devices, before one of them adds it (§8.2 Locked
 * device), opened from a sealed space it cannot open or from Devices. It asks for one scan: its
 * request as a QR code with its own mark at the centre, which the approving device shows too, so
 * matching marks name this device. It can read another device's code instead, or take the recovery
 * code: the one its synced slot holds for its account, or one typed (docs/spec/sync/keys.yaml,
 * Recovery). Every text goes to `keys.unlock` once, and the screen closes once it unlocks.
 */
export function LockedScreen({ screen }: { screen: string }) {
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const keys = useQuery(state, {});
  const run = useMutation(unlock);
  const [step, setStep] = useState<Step>({ kind: "idle" });
  const close = () => navigator.dismissed(screen);
  const request = decodeRequest(keys);
  const saved = keys?.kind === "locked" ? keys.recovery : null;
  const tried = (value: string) => {
    setStep({ kind: "busy" });
    run({ value }).then(close, (error: unknown) =>
      setStep({ kind: "failed", failure: failures.unlocking(error) }),
    );
  };
  const recover = () =>
    menus.ask({
      title: "Use a recovery code",
      message: "The code you wrote down when you made your first sealed space.",
      placeholder: "XXXXXXX-XXXXXXX-XXXXXX-XXXXXX",
      action: "Add",
      answer: tried,
    });
  return (
    <ScreenStackItem
      contentStyle={styles.screen}
      headerConfig={{ hidden: true }}
      onDismissed={close}
      screenId={screen}
      stackPresentation="fullScreenModal"
    >
      <View style={[styles.later, { paddingTop: insets.top }]}>
        <Pressable accessibilityRole="button" hitSlop={12} onPress={close}>
          <Text style={[ios ? text.body : text.button, styles.ink]}>
            {ios ? "Not Now" : "Not now"}
          </Text>
        </Pressable>
      </View>
      <ScrollView
        contentContainerStyle={[styles.content, { paddingBottom: insets.bottom + space.xl }]}
      >
        <Text accessibilityRole="header" style={[text.large, styles.ink]}>
          Add this {thisDevice}
        </Text>
        <Text style={[text.prose, styles.lede]}>
          {request === null
            ? "On a device that already opens your sealed spaces, open Settings, tap your name, then Add a device and choose Show a code instead. Scan that code here."
            : `Scan this with a ${ios ? "phone or Mac" : "phone"} that already opens your sealed spaces.`}
        </Text>
        {request === null ? null : (
          <>
            <View style={styles.code}>
              <Code value={request}>
                <DeviceMark of={request} size={56} surface={palettes.light.background.secondary} />
              </Code>
            </View>
            <Text style={[text.subhead, styles.foot]}>
              The other screen shows this same mark. If they match, it’s this {thisDevice}.
            </Text>
          </>
        )}
        {step.kind === "failed" ? (
          <View style={styles.failed}>
            <Banner failure={step.failure} />
          </View>
        ) : null}
        <View style={styles.spacer} />
        <View style={styles.actions}>
          {request === null ? (
            <Button
              busy={step.kind === "busy"}
              label="Scan its code"
              onPress={() => setStep({ kind: "scanning" })}
            />
          ) : (
            <Button
              busy={step.kind === "busy"}
              kind={ios ? "plain" : "tonal"}
              label="Scan a code instead"
              onPress={() => setStep({ kind: "scanning" })}
            />
          )}
          {saved === null ? null : (
            <Button
              busy={step.kind === "busy"}
              kind="plain"
              label="Use saved recovery code"
              onPress={() => tried(saved)}
            />
          )}
          <Button kind="plain" label="Use a recovery code" onPress={recover} />
        </View>
      </ScrollView>
      {step.kind === "scanning" ? (
        <Scanner
          hint="On a device that already opens your sealed spaces, open Settings, tap your name, then Add a device and choose Show a code instead."
          onClose={() => setStep({ kind: "idle" })}
          onScanned={tried}
          title="Scan its code"
        />
      ) : null}
    </ScreenStackItem>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    screen: { flex: 1, backgroundColor: colors.background.secondary },
    ink: { color: colors.content.primary },
    later: {
      paddingHorizontal: space.xl,
      minHeight: 44,
      flexDirection: "row",
      justifyContent: "flex-end",
      alignItems: "center",
    },
    content: { flexGrow: 1, paddingHorizontal: ios ? space.xl : space.xxl, paddingTop: space.sm },
    lede: { marginTop: space.sm, maxWidth: 340, color: colors.content.secondary },
    code: { marginTop: 64, alignItems: "center" },
    foot: {
      marginTop: space.xxl,
      paddingHorizontal: space.xxl,
      textAlign: "center",
      color: colors.content.secondary,
    },
    failed: { marginTop: space.lg },
    spacer: { flexGrow: 1, minHeight: space.xxl },
    actions: { gap: space.xs },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
