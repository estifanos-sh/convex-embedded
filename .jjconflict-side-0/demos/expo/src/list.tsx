import * as Haptics from "expo-haptics";
import * as React from "react";
import { ActivityIndicator, Pressable, StyleSheet, Text, View } from "react-native";
import type { FunctionReturnType } from "convex/server";

import type { api } from "$convex/_generated/api";
import { colors, fontSize, radius, spacing } from "./theme";

export type DocumentSummary = Omit<FunctionReturnType<typeof api.documents.read>[number], "slug">;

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

export const DocumentRow = React.memo(function DocumentRow({
  document,
  opening,
  pinned,
  onOpen,
  onTogglePin,
}: DocumentRowProps) {
  const open = React.useCallback(() => {
    onOpen(document._id);
  }, [document._id, onOpen]);
  const togglePin = React.useCallback(() => {
    void onTogglePin(document._id);
  }, [document._id, onTogglePin]);
  const select = React.useCallback(() => {
    if (process.env.EXPO_OS === "ios") void Haptics.selectionAsync();
  }, []);

  return (
    <Pressable
      accessibilityHint="Opens this document"
      accessibilityRole="button"
      onPress={open}
      onPressIn={select}
      style={({ pressed }) => [styles.row, pressed && styles.rowPressed]}
    >
      <View
        accessibilityElementsHidden
        importantForAccessibility="no-hide-descendants"
        style={styles.documentIcon}
      >
        <View style={styles.documentIconFold} />
        <View style={styles.documentIconLine} />
        <View style={[styles.documentIconLine, styles.documentIconLineShort]} />
      </View>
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
        hitSlop={8}
        onPress={togglePin}
        style={({ pressed }) => [styles.pinButton, pressed && styles.rowPressed]}
      >
        <Text style={[styles.pinGlyph, pinned && styles.pinGlyphActive]}>{pinned ? "★" : "☆"}</Text>
      </Pressable>
      {opening ? (
        <ActivityIndicator color={colors.content.secondary} size="small" />
      ) : (
        <Text
          accessibilityElementsHidden
          importantForAccessibility="no-hide-descendants"
          style={styles.chevron}
        >
          ›
        </Text>
      )}
    </Pressable>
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

const styles = StyleSheet.create({
  row: {
    minHeight: 62,
    paddingHorizontal: spacing.md,
    paddingVertical: spacing.sm,
    flexDirection: "row",
    alignItems: "center",
    gap: spacing.md,
    backgroundColor: colors.background.secondary,
    borderWidth: 1,
    borderColor: colors.border,
    borderRadius: radius.lg,
    borderCurve: "continuous",
  },
  rowPressed: {
    backgroundColor: colors.background.tertiary,
  },
  documentIcon: {
    width: 18,
    height: 22,
    borderWidth: 1.5,
    borderColor: colors.content.tertiary,
    borderRadius: 2,
    paddingHorizontal: 3,
    paddingTop: 8,
    gap: 3,
  },
  documentIconFold: {
    position: "absolute",
    top: -1,
    right: -1,
    width: 7,
    height: 7,
    borderLeftWidth: 1.5,
    borderBottomWidth: 1.5,
    borderColor: colors.content.tertiary,
    backgroundColor: colors.background.secondary,
  },
  documentIconLine: {
    width: 9,
    height: 1.5,
    backgroundColor: colors.content.tertiary,
    borderRadius: 1,
  },
  documentIconLineShort: {
    width: 6,
  },
  rowCopy: {
    flex: 1,
    gap: spacing.xs,
  },
  rowTitle: {
    color: colors.content.primary,
    fontSize: fontSize.body,
    fontWeight: "600",
  },
  rowMeta: {
    color: colors.content.tertiary,
    fontSize: fontSize.caption,
  },
  chevron: {
    color: colors.content.tertiary,
    fontSize: 24,
    fontWeight: "300",
  },
  pinButton: {
    width: 32,
    height: 32,
    alignItems: "center",
    justifyContent: "center",
    borderRadius: radius.sm,
    borderCurve: "continuous",
  },
  pinGlyph: {
    color: colors.content.tertiary,
    fontSize: 18,
    lineHeight: 22,
  },
  pinGlyphActive: {
    color: colors.content.primary,
  },
});
