import { type AndroidSymbol, type SFSymbol, SymbolView } from "expo-symbols";
import { Pressable, StyleSheet, Text, View } from "react-native";

import type { DocumentStatus, DocumentStatusPhase, DocumentStatusTone } from "./status";
import { palettes, radius, space, type, usePalette, useScheme, type Palette } from "./theme";

const ios = process.env.EXPO_OS === "ios";

/** Each phase's symbol: SF Symbols as the Swift demo shows them, Material Symbols as the Kotlin one. */
const symbols = {
  connecting: { ios: "icloud", android: "cloud" },
  offline: { ios: "icloud.slash", android: "cloud_off" },
  opening: { ios: "icloud", android: "cloud" },
  outdated: { ios: "exclamationmark.triangle", android: "warning" },
  retry: { ios: "exclamationmark.icloud", android: "sync_problem" },
  saving: { ios: "icloud.and.arrow.up", android: "cloud_upload" },
  synced: { ios: "checkmark.icloud", android: "cloud_done" },
  unsaved: { ios: "pencil.circle", android: "edit" },
} satisfies Record<DocumentStatusPhase, { ios: SFSymbol; android: AndroidSymbol }>;

function tones(colors: Palette): Record<DocumentStatusTone, string> {
  return {
    error: colors.status.rejected,
    idle: colors.content.tertiary,
    progress: colors.status.syncing,
    success: colors.status.synced,
    warning: colors.status.offline,
  };
}

/**
 * Where the writes and the link to the deployment stand, in a navigation bar; a failed save makes
 * it a button that retries.
 */
export function StatusPill({ status, onRetry }: { status: DocumentStatus; onRetry?: () => void }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const content = (
    <>
      <SymbolView
        animationSpec={
          status.phase === "connecting" ? { effect: { type: "pulse" }, repeating: true } : undefined
        }
        name={symbols[status.phase]}
        size={ios ? 15 : 16}
        tintColor={tones(colors)[status.tone]}
        weight={ios ? "semibold" : undefined}
      />
      <Text maxFontSizeMultiplier={1.4} numberOfLines={1} style={styles.label}>
        {status.label}
      </Text>
    </>
  );
  if (status.phase === "retry" && onRetry !== undefined) {
    return (
      <Pressable
        accessibilityHint="Saves the title again"
        accessibilityLabel={status.accessibilityLabel}
        accessibilityRole="button"
        android_ripple={{ color: colors.background.hover }}
        onPress={onRetry}
        style={({ pressed }) => [styles.pill, ios && pressed && styles.pressed]}
      >
        {content}
      </Pressable>
    );
  }
  return (
    <View
      accessibilityLabel={status.accessibilityLabel}
      accessibilityLiveRegion="polite"
      accessibilityRole="text"
      accessible
      style={styles.pill}
    >
      {content}
    </View>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    pill: {
      minHeight: 30,
      paddingHorizontal: space.md,
      flexDirection: "row",
      alignItems: "center",
      gap: 5,
      overflow: "hidden",
      borderRadius: radius.pill,
      ...(ios
        ? {}
        : {
            backgroundColor: colors.background.secondary,
            borderWidth: 1,
            borderColor: colors.line.standard,
          }),
    },
    pressed: {
      opacity: 0.6,
    },
    label: {
      fontFamily: type.family,
      color: colors.content.secondary,
      fontSize: type.size.footnote,
      fontWeight: "600",
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
