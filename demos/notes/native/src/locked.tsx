import { useMutation } from "convex/react";
import { useState } from "react";
import { ScrollView, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { account, menus } from "./client";
import { saidOfCode } from "./failure";
import { Icon } from "./icon";
import { unlock } from "./keys";
import { Code } from "./qr";
import { Scanner } from "./scanner";
import { mono, palettes, radius, space, type, usePalette, useScheme, type Palette } from "./theme";
import { Banner, Button, Prose } from "./ui";

/**
 * A signed-in device whose account already has devices, before one of them approves it (§8.2
 * Locked device): it shows its request for an unlocked device to scan, or reads that device's
 * link code by camera or typed. Either way the text goes to `keys.unlock` once.
 */
export function LockedScreen({
  request,
  onLater,
}: {
  request: string | null;
  onLater: () => void;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const run = useMutation(unlock);
  const [scanning, setScanning] = useState(false);
  const [step, setStep] = useState<
    { kind: "idle" } | { kind: "busy" } | { kind: "failed"; message: string }
  >({ kind: "idle" });
  const tried = (value: string) => {
    setScanning(false);
    setStep({ kind: "busy" });
    run({ value }).then(
      () => setStep({ kind: "idle" }),
      (error: unknown) => setStep({ kind: "failed", message: saidOfCode(error) }),
    );
  };
  const ask = (title: string, message: string) =>
    menus.ask({
      title,
      message,
      placeholder: "XXXXXXX-XXXXXXX-XXXXXX-XXXXXX",
      action: "Unlock",
      answer: tried,
    });
  return (
    <ScrollView
      contentContainerStyle={[
        styles.content,
        { paddingTop: insets.top + space.xxxl, paddingBottom: insets.bottom + space.xxl },
      ]}
      style={styles.screen}
    >
      <Icon color={colors.status.sealed} name="sealed" size={48} />
      <Text accessibilityRole="header" style={styles.title}>
        This device is locked
      </Text>
      <Prose center>
        {request === null
          ? `Private spaces open on the devices ${account.state.get().name ?? "you"} already uses. Scan the code under Settings, Devices, Add a device on one of them.`
          : "Open Settings, Devices, Add a device on one of your other devices and point it at this code."}
      </Prose>
      {request === null ? null : (
        <View style={styles.request}>
          <Code size={240} value={request} />
          <Text selectable style={styles.mono}>
            {request}
          </Text>
        </View>
      )}
      {step.kind === "failed" ? <Banner message={step.message} /> : null}
      <View style={styles.actions}>
        <Button
          busy={step.kind === "busy"}
          glyph="scanCode"
          label="Scan code"
          onPress={() => setScanning(true)}
        />
        <Button
          kind="secondary"
          label="Type code"
          onPress={() => ask("Type the link code", "Settings, Devices, Add a device shows it.")}
        />
      </View>
      <Text
        onPress={() => ask("Recovery code", "The code you wrote down when this account was made.")}
        style={styles.footnote}
      >
        Lost every device? Use your recovery code.
      </Text>
      <Text onPress={onLater} style={styles.later}>
        Not now
      </Text>
      {scanning ? (
        <Scanner
          hint="On your other device: Settings, Devices, Add a device."
          onClose={() => setScanning(false)}
          onScanned={tried}
          title="Scan the link code"
        />
      ) : null}
    </ScrollView>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    screen: { flex: 1, backgroundColor: colors.background.primary },
    content: {
      flexGrow: 1,
      alignItems: "center",
      justifyContent: "center",
      gap: space.lg,
      paddingHorizontal: space.xxl,
    },
    title: {
      fontFamily: type.family,
      fontSize: type.size.title,
      fontWeight: "600",
      color: colors.content.primary,
      textAlign: "center",
    },
    request: {
      alignItems: "center",
      gap: space.md,
      padding: space.lg,
      backgroundColor: colors.background.secondary,
      borderRadius: radius.large,
      borderCurve: "continuous",
    },
    mono: {
      maxWidth: 240,
      fontFamily: mono,
      fontSize: type.size.caption,
      color: colors.content.secondary,
      textAlign: "center",
    },
    actions: { alignSelf: "stretch", maxWidth: 400, width: "100%", gap: space.sm },
    footnote: {
      fontFamily: type.family,
      fontSize: type.size.footnote,
      color: colors.content.accent,
      textAlign: "center",
    },
    later: {
      fontFamily: type.family,
      fontSize: type.size.footnote,
      color: colors.content.tertiary,
      textAlign: "center",
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
