import { api } from "$convex/_generated/api";
import { ConvexAuthProvider, useAuthActions } from "@convex-dev/auth/react";
import { useConvexAuth, usePaginatedQuery, useQuery } from "convex/react";
import * as SecureStore from "expo-secure-store";
import { StatusBar } from "expo-status-bar";
import { useEffect, useState, useSyncExternalStore } from "react";
import { BackHandler, ScrollView, StyleSheet, View } from "react-native";
import { SafeAreaProvider, useSafeAreaInsets } from "react-native-safe-area-context";
import {
  ScreenStack,
  ScreenStackHeaderLeftView,
  ScreenStackHeaderRightView,
  ScreenStackItem,
} from "react-native-screens";

import { QueryBoundary } from "./boundary";
import { account, client, navigator } from "./client";
import { CommentsSheet } from "./comments";
import { createPage, createSpace } from "./commands";
import { decodeFailure, decodeStorage, refused } from "./failure";
import { HistorySheet } from "./history";
import { JoinScreen, ScanJoinScreen } from "./join";
import {
  barRoom,
  ComposeFab,
  fabRoom,
  GlassBar,
  HomeHead,
  HomeList,
  AccountButton,
  SyncBadge,
  Sidebar,
} from "./home";
import { MenuHost } from "./host";
import { decodeRequest, state as keysState } from "./keys";
import { Links } from "./links";
import { LockedScreen } from "./locked";
import type { Screen } from "./navigator";
import { PageScreen } from "./page";
import { SearchScreen } from "./search";
import { AddScreen, ApproveSheet, DevicesScreen, RecoveryScreen, SettingsScreen } from "./settings";
import { ShareSheet } from "./share";
import { SignInScreen } from "./signin";
import { SpaceScreen } from "./space";
import { useStanding } from "./stance";
import { TrashScreen } from "./trash";
import {
  ground,
  ios,
  layout,
  palettes,
  space,
  usePalette,
  useScheme,
  useWide,
  type Palette,
} from "./theme";
import { Banner, Button, Empty } from "./ui";

export function App() {
  return (
    <SafeAreaProvider>
      <ConvexAuthProvider
        client={client}
        api={{
          refreshSession: api.auth.refreshSession,
          signOut: api.auth.signOut,
          isAuthenticated: api.auth.isAuthenticated,
        }}
        storage={secure}
        ambientSignIns={[]}
      >
        <Root />
        {ios ? null : <MenuHost />}
      </ConvexAuthProvider>
      <StatusBar style="auto" />
    </SafeAreaProvider>
  );
}

/** The session Convex Auth keeps on this device, in the Keychain or the Android Keystore. */
const secure = {
  getItem: SecureStore.getItemAsync,
  setItem: SecureStore.setItemAsync,
  removeItem: SecureStore.deleteItemAsync,
};

/** Signed out, the sign-in; signed in, the workspace of the user `people.me` names, behind its lock. */
function Root() {
  const { isLoading, isAuthenticated } = useConvexAuth();
  const { signOut } = useAuthActions();
  if (isLoading) return <Unnamed />;
  if (!isAuthenticated) return <SignInScreen />;
  return (
    <QueryBoundary fallback={(error, retry) => <Failed error={error} onRetry={retry} />}>
      <Named signOut={signOut} />
    </QueryBoundary>
  );
}

/** The workspace once the deployment named the signed-in user, which `account` then holds. */
function Named({ signOut }: { signOut: () => Promise<void> }) {
  const me = useQuery(api.people.me, {});
  useEffect(() => {
    if (me === undefined || me === null) return;
    account.state.write({
      kind: "signedIn",
      user: me.user,
      name: me.name,
      signOut: () => void signOut(),
    });
    return () => account.state.write({ kind: "unread" });
  }, [me?.user, me?.name, signOut]);
  if (me === undefined || me === null) return <Unnamed />;
  return <Signed key={me.user} />;
}

/**
 * Before the deployment confirms the session and names its user: nothing while it answers, or,
 * while the deployment speaks another wire contract, its refusal, since neither answer comes until
 * the two match (docs/spec/sync/replication.yaml, Mismatch).
 */
function Unnamed() {
  const styles = sheets[useScheme()];
  if (useStanding().kind !== "outdated") return null;
  return (
    <View style={[styles.ground, styles.failed]}>
      <Empty
        body="This app and its server are on different versions, so nothing can load yet. It carries on by itself once they match."
        failure={refused("EMBEDDED_PROTOCOL_MISMATCH")}
        title="Needs an update"
      />
    </View>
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
 * The workspace as one native stack: on a phone Home is its root and everything pushes over it;
 * on a wide window the sidebar stands beside the page (§8.2 Shell). iOS's root carries the large
 * title and the account's menu, with Search and compose floating on glass at the bottom; Android's
 * has Material's top app bar over the headline, and the compose FAB.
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
            hidden: wide || !ios,
            title: "",
            backgroundColor: ground(colors),
            color: colors.content.primary,
            titleColor: colors.content.primary,
            hideShadow: true,
            children: ios ? (
              <>
                <ScreenStackHeaderLeftView>
                  <SyncBadge />
                </ScreenStackHeaderLeftView>
                <ScreenStackHeaderRightView>
                  <AccountButton />
                </ScreenStackHeaderRightView>
              </>
            ) : undefined,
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
          ) : ios ? (
            <View style={styles.ground}>
              <ScrollView
                contentContainerStyle={{ paddingBottom: insets.bottom + barRoom }}
                contentInsetAdjustmentBehavior="automatic"
                style={styles.ground}
              >
                <HomeList />
              </ScrollView>
              <GlassBar />
            </View>
          ) : (
            <View style={styles.ground}>
              <HomeHead />
              <ScrollView
                contentContainerStyle={{ paddingBottom: insets.bottom + fabRoom }}
                style={styles.ground}
              >
                <HomeList />
              </ScrollView>
              <ComposeFab />
            </View>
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
    case "space":
      return <SpaceScreen screen={key} space={route.space} />;
    case "search":
      return <SearchScreen initial={route.query} screen={key} />;
    case "trash":
      return <TrashScreen screen={key} />;
    case "settings":
      return <SettingsScreen screen={key} />;
    case "devices":
      return <DevicesScreen screen={key} />;
    case "add":
      return <AddScreen screen={key} />;
    case "approve":
      return <ApproveSheet request={route.request} screen={key} />;
    case "recovery":
      return <RecoveryScreen screen={key} />;
    case "share":
      return <ShareSheet screen={key} space={route.space} />;
    case "join":
      return <JoinScreen screen={key} text={route.text} />;
    case "scan":
      return <ScanJoinScreen screen={key} />;
    case "history":
      return <HistorySheet page={route.page} screen={key} space={route.space} />;
    case "comments":
      return <CommentsSheet page={route.page} screen={key} space={route.space} />;
  }
}

function NewPage() {
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: 1 });
  const first = spaces.results[0];
  if (first === undefined) return <Button label="New space" onPress={createSpace} />;
  return <Button label="New page" onPress={() => void createPage(first, null, true)} />;
}

function Failed({ error, onRetry }: { error: unknown; onRetry: () => void }) {
  const styles = sheets[useScheme()];
  return (
    <View style={[styles.ground, styles.failed]}>
      {decodeStorage(error) === undefined ? (
        <Banner action="Try again" failure={decodeFailure(error)} onPress={onRetry} />
      ) : (
        <Banner failure={decodeFailure(error)} />
      )}
    </View>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    ground: { flex: 1, backgroundColor: ground(colors) },
    split: { flex: 1, flexDirection: "row" },
    sidebar: {
      width: layout.sidebar,
      flexGrow: 0,
      backgroundColor: colors.background.primary,
      borderRightWidth: StyleSheet.hairlineWidth,
      borderRightColor: colors.line.standard,
    },
    canvas: { flex: 1, backgroundColor: colors.background.secondary },
    failed: { justifyContent: "center", padding: space.xxl },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
