import * as Haptics from "expo-haptics";
import { SymbolView } from "expo-symbols";
import * as React from "react";
import { ActivityIndicator, Pressable, StyleSheet, Text, View } from "react-native";
import type { FunctionReturnType } from "convex/server";

import type { api } from "$convex/_generated/api";
import { palettes, radius, space, type, usePalette, useScheme, type Palette } from "./theme";

export type DocumentSummary = Pick<
  FunctionReturnType<typeof api.pages.list>["page"][number],
  "_id" | "title" | "updatedAt"
>;

export type DocumentRowProps = {
  document: DocumentSummary;
  opening: boolean;
  pinned: boolean;
  onOpen: (id: DocumentSummary["_id"]) => void;
  onTogglePin: (id: DocumentSummary["_id"]) => void | Promise<void>;
};

const documentDateFormatter = new Intl.DateTimeFormat(undefined, {
  day: "numeric",
  hour: "numeric",
  minute: "2-digit",
  month: "short",
});

const ios = process.env.EXPO_OS === "ios";

export const DocumentRow = React.memo(function DocumentRow({
  document,
  opening,
  pinned,
  onOpen,
  onTogglePin,
}: DocumentRowProps) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const open = React.useCallback(() => {
    onOpen(document._id);
  }, [document._id, onOpen]);
  const togglePin = React.useCallback(() => {
    if (ios) void Haptics.selectionAsync();
    void onTogglePin(document._id);
  }, [document._id, onTogglePin]);

  return (
    <View style={styles.card}>
      <Pressable
        accessibilityHint="Opens this document"
        accessibilityRole="button"
        android_ripple={{ color: colors.background.hover }}
        onPress={open}
        style={({ pressed }) => [styles.row, ios && pressed && styles.rowPressed]}
      >
        <SymbolView
          name={{ ios: "doc.text", android: "article" }}
          size={ios ? 20 : 24}
          tintColor={colors.content.tertiary}
        />
        <View style={styles.rowCopy}>
          <Text numberOfLines={1} style={styles.rowTitle}>
            {document.title || "Untitled"}
          </Text>
          <Text style={styles.rowMeta}>{documentDateFormatter.format(document.updatedAt)}</Text>
        </View>
        <Pressable
          accessibilityHint="Keeps this document listed on this device only"
          accessibilityLabel={pinned ? "Unpin document" : "Pin document"}
          accessibilityRole="button"
          accessibilityState={{ selected: pinned }}
          android_ripple={{ color: colors.background.hover, borderless: true, radius: 20 }}
          hitSlop={ios ? 8 : 4}
          onPress={togglePin}
          style={({ pressed }) => [styles.pinButton, ios && pressed && styles.pinPressed]}
        >
          <SymbolView
            name={{ ios: pinned ? "star.fill" : "star", android: "star" }}
            size={ios ? 17 : 24}
            tintColor={pinned ? colors.content.accent : colors.content.tertiary}
          />
        </Pressable>
        {opening ? (
          <ActivityIndicator color={colors.content.secondary} size="small" />
        ) : (
          <SymbolView
            name={{ ios: "chevron.right", android: "chevron_right" }}
            size={ios ? 13 : 24}
            tintColor={colors.content.tertiary}
            weight={ios ? "semibold" : undefined}
          />
        )}
      </Pressable>
    </View>
  );
}, documentRowIsEqual);

function documentRowIsEqual(left: DocumentRowProps, right: DocumentRowProps): boolean {
  return (
    left.document._id === right.document._id &&
    left.document.title === right.document.title &&
    left.document.updatedAt === right.document.updatedAt &&
    left.opening === right.opening &&
    left.pinned === right.pinned &&
    left.onOpen === right.onOpen &&
    left.onTogglePin === right.onTogglePin
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    card: {
      overflow: "hidden",
      backgroundColor: colors.background.secondary,
      borderWidth: 1,
      borderColor: colors.line.standard,
      borderRadius: radius.small,
      borderCurve: "continuous",
    },
    row: {
      minHeight: 62,
      paddingLeft: space.md,
      paddingRight: ios ? space.md : space.sm,
      paddingVertical: space.sm,
      flexDirection: "row",
      alignItems: "center",
      gap: space.md,
    },
    rowPressed: {
      backgroundColor: colors.background.tertiary,
    },
    rowCopy: {
      flex: 1,
      gap: space.xs,
    },
    rowTitle: {
      fontFamily: type.family,
      color: colors.content.primary,
      fontSize: type.size.body,
      fontWeight: "600",
    },
    rowMeta: {
      fontFamily: type.family,
      color: colors.content.tertiary,
      fontSize: type.size.caption,
    },
    pinButton: {
      width: ios ? 32 : 40,
      height: ios ? 32 : 40,
      alignItems: "center",
      justifyContent: "center",
    },
    pinPressed: {
      opacity: 0.5,
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
