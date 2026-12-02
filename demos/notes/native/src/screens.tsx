import type { ReactNode } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { ScreenStackItem } from "react-native-screens";

import { navigator } from "./client";
import { palettes, space, type, usePalette, useScheme, type Palette } from "./theme";
import { Title } from "./ui";

/**
 * A screen pushed over the workspace under the platform's own bar: iOS's back button and edge
 * swipe, Android's back arrow and system back.
 */
export function Pushed({
  screen,
  title,
  children,
  trailing,
  scrolls = true,
}: {
  screen: string;
  title: string;
  children: ReactNode;
  trailing?: ReactNode;
  scrolls?: boolean;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  return (
    <ScreenStackItem
      contentStyle={styles.ground}
      headerConfig={{
        title,
        backgroundColor: colors.background.primary,
        color: colors.content.primary,
        titleColor: colors.content.primary,
        titleFontFamily: type.family,
        hideShadow: true,
        children: trailing,
      }}
      onDismissed={() => navigator.dismissed(screen)}
      screenId={screen}
    >
      {scrolls ? (
        <ScrollView
          contentContainerStyle={styles.content}
          contentInsetAdjustmentBehavior="automatic"
          keyboardShouldPersistTaps="handled"
          style={styles.ground}
        >
          {children}
        </ScrollView>
      ) : (
        children
      )}
    </ScreenStackItem>
  );
}

/**
 * A sheet over the screen that opened it: iOS's sheet with its medium and large detents and
 * grabber, Android's modal bottom sheet, both colored by the theme's sheet surface.
 */
export function Sheet({
  screen,
  title,
  children,
  trailing,
}: {
  screen: string;
  title: string;
  children: ReactNode;
  trailing?: ReactNode;
}) {
  const styles = sheets[useScheme()];
  return (
    <ScreenStackItem
      contentStyle={styles.sheet}
      headerConfig={{ hidden: true }}
      onDismissed={() => navigator.dismissed(screen)}
      screenId={screen}
      sheetAllowedDetents={[0.62, 1]}
      sheetCornerRadius={20}
      sheetExpandsWhenScrolledToEdge
      sheetGrabberVisible
      stackPresentation="formSheet"
    >
      <View style={styles.sheetHead}>
        <Title>{title}</Title>
        <View style={styles.trailing}>{trailing}</View>
      </View>
      <ScrollView
        contentContainerStyle={styles.sheetContent}
        keyboardShouldPersistTaps="handled"
        nestedScrollEnabled
        style={styles.sheet}
      >
        {children}
      </ScrollView>
    </ScreenStackItem>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    ground: { flex: 1, backgroundColor: colors.background.primary },
    content: { paddingBottom: space.xxxl, gap: space.sm },
    sheet: { flex: 1, backgroundColor: colors.background.secondary },
    sheetHead: {
      paddingTop: space.xxl,
      paddingHorizontal: space.xl,
      paddingBottom: space.md,
      flexDirection: "row",
      alignItems: "center",
      backgroundColor: colors.background.secondary,
    },
    trailing: { marginLeft: "auto", flexDirection: "row", gap: space.xs },
    sheetContent: { paddingBottom: space.xxxl, gap: space.sm },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
