import { api } from "$convex/_generated/api";
import { ConvexProvider, usePaginatedQuery, useQuery } from "convex/react";
import { StatusBar } from "expo-status-bar";
import { useEffect, useState, useSyncExternalStore } from "react";
import { BackHandler, ScrollView, StyleSheet, View } from "react-native";
import { SafeAreaProvider, useSafeAreaInsets } from "react-native-safe-area-context";
import { ScreenStack, ScreenStackHeaderRightView, ScreenStackItem } from "react-native-screens";

import { QueryBoundary } from "./boundary";
import { account, client, menus, navigator } from "./client";
import { CommentsSheet } from "./comments";
import { said } from "./failure";
import { HistorySheet } from "./history";
import { MenuHost } from "./host";
import { decodeRequest, state as keysState } from "./keys";
import { Links } from "./links";
import { LockedScreen } from "./locked";
import type { Screen } from "./navigator";
import { PageScreen } from "./page";
import { SearchScreen } from "./search";
import { DevicesScreen, SettingsScreen } from "./settings";
import { ShareSheet } from "./share";
import { createPage, createSpace, Sidebar } from "./sidebar";
import { SignInScreen } from "./signin";
import { TrashScreen } from "./trash";
import {
  ios,
  layout,
  palettes,
  space,
  type,
  usePalette,
  useScheme,
  useWide,
  type Palette,
} from "./theme";
import { Banner, Button, Empty, IconButton } from "./ui";

import { spaceName } from "../../lib/workspace";

export function App() {
  return (
    <SafeAreaProvider>
      <ConvexProvider client={client}>
        <Root />
        {ios ? null : <MenuHost />}
      </ConvexProvider>
      <StatusBar style="auto" />
    </SafeAreaProvider>
  );
}

/** Signed out, the sign-in; signed in, the workspace for that name, behind its lock. */
function Root() {
  const { name } = useSyncExternalStore(account.state.subscribe, account.state.get);
  if (name === null) return <SignInScreen />;
  return (
    <QueryBoundary fallback={(error, retry) => <Failed error={error} onRetry={retry} />}>
      <Signed key={name} />
    </QueryBoundary>
  );
}

function Signed() {
  const keys = useQuery(keysState, {});
  const [later, setLater] = useState(false);
  if (keys?.kind === "locked" && !later)
    return <LockedScreen onLater={() => setLater(true)} request={decodeRequest(keys)} />;
  return <Shell />;
}

/**
 * The workspace as one native stack: on a phone the sidebar is its root and a page pushes over it;
 * on a wide window the sidebar stands beside the page (§8.2 Shell). Settings, Search and Trash push;
 * Share, History and Comments are sheets.
 */
function Shell() {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const wide = useWide();
  const insets = useSafeAreaInsets();
  const screens = useSyncExternalStore(navigator.screens.subscribe, navigator.screens.get);
  const beside = useSyncExternalStore(navigator.beside.subscribe, navigator.beside.get);
  useEffect(() => {
    const subscription = BackHandler.addEventListener("hardwareBackPress", () => {
      if (navigator.screens.get().length === 0) return false;
      navigator.pop();
      return true;
    });
    return () => subscription.remove();
  }, []);
  const shown = screens.filter((screen) => !(wide && screen.route.kind === "page"));
  return (
    <>
      <Links />
      <ScreenStack style={styles.ground}>
        <ScreenStackItem
          contentStyle={styles.ground}
          headerConfig={{
            hidden: wide,
            title: "Notes",
            largeTitle: ios,
            largeTitleFontFamily: type.family,
            largeTitleColor: colors.content.primary,
            largeTitleBackgroundColor: colors.background.primary,
            largeTitleHideShadow: true,
            backgroundColor: colors.background.primary,
            color: colors.content.primary,
            titleColor: colors.content.primary,
            titleFontFamily: type.family,
            hideShadow: true,
            children: (
              <ScreenStackHeaderRightView>
                <NewButton />
              </ScreenStackHeaderRightView>
            ),
          }}
          screenId="workspace"
        >
          {wide ? (
            <View style={styles.split}>
              <ScrollView
                contentContainerStyle={{ paddingTop: insets.top + space.sm }}
                style={styles.sidebar}
              >
                <Sidebar />
              </ScrollView>
              <View style={[styles.canvas, { paddingTop: insets.top }]}>
                {beside === null ? (
                  <Empty
                    body="Pick a page in the sidebar, or start a new one."
                    glyph="page"
                    title="No page open"
                  >
                    <NewPage />
                  </Empty>
                ) : (
                  <PageScreen
                    key={beside.page}
                    page={beside.page}
                    screen={null}
                    space={beside.space}
                  />
                )}
              </View>
            </View>
          ) : (
            <ScrollView contentInsetAdjustmentBehavior="automatic" style={styles.ground}>
              <Sidebar />
            </ScrollView>
          )}
        </ScreenStackItem>
        {shown.map((screen) => (
          <Routed key={screen.key} screen={screen} />
        ))}
      </ScreenStack>
    </>
  );
}

function Routed({ screen }: { screen: Screen }) {
  const { key, route } = screen;
  switch (route.kind) {
    case "page":
      return <PageScreen page={route.page} screen={key} space={route.space} />;
    case "search":
      return <SearchScreen initial={route.query} screen={key} />;
    case "trash":
      return <TrashScreen screen={key} />;
    case "settings":
      return <SettingsScreen screen={key} />;
    case "devices":
      return <DevicesScreen screen={key} />;
    case "share":
      return <ShareSheet screen={key} space={route.space} />;
    case "history":
      return <HistorySheet page={route.page} screen={key} space={route.space} />;
    case "comments":
      return <CommentsSheet page={route.page} screen={key} space={route.space} />;
  }
}

/** The root bar's new: a page in one of the spaces, or a new space. */
function NewButton() {
  const wide = useWide();
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: 32 });
  const editable = spaces.results.filter((each) => each.member.role !== "viewer");
  return (
    <IconButton
      glyph="new"
      label="New"
      onPress={() =>
        menus.show("New", [
          ...editable.map((each) => ({
            label: `Page in ${spaceName(each) ?? "your private space"}`,
            glyph: "page" as const,
            run: () => void createPage(each, null, wide),
          })),
          { label: "Space", glyph: "space" as const, run: createSpace },
        ])
      }
    />
  );
}

function NewPage() {
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: 1 });
  const first = spaces.results[0];
  if (first === undefined) return <Button glyph="new" label="New space" onPress={createSpace} />;
  return <Button glyph="new" label="New page" onPress={() => void createPage(first, null, true)} />;
}

function Failed({ error, onRetry }: { error: unknown; onRetry: () => void }) {
  const styles = sheets[useScheme()];
  return (
    <View style={[styles.ground, styles.failed]}>
      <Banner action="Try again" message={said(error)} onPress={onRetry} />
    </View>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    ground: { flex: 1, backgroundColor: colors.background.primary },
    split: { flex: 1, flexDirection: "row" },
    sidebar: {
      width: layout.sidebar,
      flexGrow: 0,
      backgroundColor: colors.background.primary,
      borderRightWidth: StyleSheet.hairlineWidth,
      borderRightColor: colors.line.whisper,
    },
    canvas: { flex: 1, backgroundColor: colors.background.secondary },
    failed: { justifyContent: "center", padding: space.xxl },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
