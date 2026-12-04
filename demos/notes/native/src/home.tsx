import { api } from "$convex/_generated/api";
import { usePaginatedQuery } from "convex/react";
import { useSyncExternalStore } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { account, menus, navigator } from "./client";
import { Icon } from "./icon";
import { spoken, StatusGlyph, useStanding } from "./pill";
import { Avatar, createPage, createSpace, openAccount } from "./sidebar";
import { icon, palettes, radius, space, type, usePalette, useScheme, type Palette } from "./theme";
import { IconButton } from "./ui";

import { spaceName } from "../../lib/workspace";

function useName(): string {
  return useSyncExternalStore(account.state.subscribe, account.state.get).name ?? "";
}

/**
 * Android's home bar, Material 3's top search bar: one field that opens search, the account's
 * avatar trailing inside it with the standing's glyph as its badge.
 */
export function HomeBar() {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const name = useName();
  const state = useStanding();
  return (
    <View style={[styles.top, { paddingTop: insets.top + space.sm }]}>
      <View style={styles.bar}>
        <Pressable
          accessibilityRole="search"
          android_ripple={{ color: colors.background.hover }}
          onPress={() => navigator.push({ kind: "search", query: "" })}
          style={styles.field}
        >
          <Icon color={colors.content.secondary} name="search" size={icon.xl} />
          <Text numberOfLines={1} style={styles.hint}>
            Search your pages
          </Text>
        </Pressable>
        <Pressable
          accessibilityHint="Opens your account's menu"
          accessibilityLabel={`${name}, ${spoken(state)}`}
          accessibilityRole="button"
          android_ripple={{ color: colors.background.hover, borderless: true, radius: 24 }}
          onPress={() => openAccount(name, state)}
          style={styles.avatar}
        >
          <View>
            <Avatar name={name} size={32} />
            <StatusGlyph badge />
          </View>
        </Pressable>
      </View>
    </View>
  );
}

/** iOS's leading bar item: the account's avatar with the standing's glyph beside it. */
export function AccountButton() {
  const styles = sheets[useScheme()];
  const name = useName();
  const state = useStanding();
  return (
    <Pressable
      accessibilityHint="Opens your account's menu"
      accessibilityLabel={`${name}, ${spoken(state)}`}
      accessibilityRole="button"
      hitSlop={8}
      onPress={() => openAccount(name, state)}
      style={({ pressed }) => [styles.account, pressed && styles.pressed]}
    >
      <Avatar name={name} size={28} />
      <StatusGlyph />
    </Pressable>
  );
}

/** A new page in one of the spaces this account edits, or a new space. */
function useCompose(wide: boolean): () => void {
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: 32 });
  const editable = spaces.results.filter((each) => each.member.role !== "viewer");
  return () =>
    menus.show("New", [
      ...editable.map((each) => ({
        label: `Page in ${spaceName(each) ?? "your private space"}`,
        glyph: "page" as const,
        run: () => void createPage(each, null, wide),
      })),
      { label: "Space", glyph: "space" as const, run: createSpace },
    ]);
}

/** iOS's trailing bar item: compose. */
export function ComposeButton({ wide }: { wide: boolean }) {
  const colors = usePalette();
  const compose = useCompose(wide);
  return <IconButton color={colors.accent.base} glyph="compose" label="New" onPress={compose} />;
}

/** Android's floating action button: compose, above the navigation bar. */
export function ComposeFab() {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const compose = useCompose(false);
  return (
    <View style={[styles.fab, { bottom: insets.bottom + space.lg }]}>
      <Pressable
        accessibilityLabel="New"
        accessibilityRole="button"
        android_ripple={{ color: colors.background.hover }}
        onPress={compose}
        style={styles.fabButton}
      >
        <Icon color={colors.content.onAccent} name="compose" size={icon.xl} />
      </Pressable>
    </View>
  );
}

/** Room under the list for the floating action button. */
export const fabRoom = 56 + 2 * space.lg;

function sheet(colors: Palette) {
  return StyleSheet.create({
    top: { paddingHorizontal: space.lg, paddingBottom: space.sm },
    bar: {
      height: 56,
      flexDirection: "row",
      alignItems: "center",
      overflow: "hidden",
      borderRadius: radius.pill,
      backgroundColor: colors.background.inset,
    },
    field: {
      flex: 1,
      height: 56,
      paddingLeft: space.lg,
      flexDirection: "row",
      alignItems: "center",
      gap: space.lg,
    },
    hint: {
      flexShrink: 1,
      fontFamily: type.family,
      fontSize: type.size.text,
      color: colors.content.secondary,
    },
    avatar: {
      width: 48,
      height: 48,
      marginRight: space.xs,
      alignItems: "center",
      justifyContent: "center",
    },
    account: { flexDirection: "row", alignItems: "center", gap: space.sm, paddingHorizontal: 2 },
    pressed: { opacity: 0.6 },
    fab: {
      position: "absolute",
      right: space.lg,
      borderRadius: radius.large - 4,
      backgroundColor: colors.accent.base,
      elevation: 3,
      shadowColor: colors.shadow.e2,
      shadowOpacity: 1,
      shadowRadius: 6,
      shadowOffset: { width: 0, height: 3 },
    },
    fabButton: {
      width: 56,
      height: 56,
      alignItems: "center",
      justifyContent: "center",
      overflow: "hidden",
      borderRadius: radius.large - 4,
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
