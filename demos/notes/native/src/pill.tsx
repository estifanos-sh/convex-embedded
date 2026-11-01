import { type AndroidSymbol, type SFSymbol, SymbolView } from "expo-symbols";
import { Pressable, StyleSheet, Text, View } from "react-native";

import type { DocumentStatus, DocumentStatusPhase, DocumentStatusTone } from "./status";
import { colors, fontSize, radius, spacing } from "./theme";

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

const tones = {
  error: colors.content.error,
  idle: colors.content.tertiary,
  progress: colors.status.progress,
  success: colors.status.success,
  warning: colors.status.warning,
} satisfies Record<DocumentStatusTone, string>;

/**
 * Where the writes and the link to the deployment stand, in a navigation bar; a failed save makes
 * it a button that retries.
 */
export function StatusPill({ status, onRetry }: { status: DocumentStatus; onRetry?: () => void }) {
  const content = (
    <>
      <SymbolView
        animationSpec={
          status.phase === "connecting" ? { effect: { type: "pulse" }, repeating: true } : undefined
        }
        name={symbols[status.phase]}
        size={ios ? 15 : 16}
        tintColor={tones[status.tone]}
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
        android_ripple={{ color: colors.ripple }}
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

const styles = StyleSheet.create({
  pill: {
    minHeight: 30,
    paddingHorizontal: spacing.md,
    flexDirection: "row",
    alignItems: "center",
    gap: 5,
    overflow: "hidden",
    borderRadius: radius.full,
    ...(ios
      ? {}
      : {
          backgroundColor: colors.background.secondary,
          borderWidth: 1,
          borderColor: colors.border,
        }),
  },
  pressed: {
    opacity: 0.6,
  },
  label: {
    color: colors.content.secondary,
    fontSize: fontSize.footnote,
    fontWeight: "600",
  },
});
