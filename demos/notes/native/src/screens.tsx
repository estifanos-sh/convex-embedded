import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  FlatList,
  type FlatListProps,
  Keyboard,
  type LayoutChangeEvent,
  type NativeScrollEvent,
  type NativeSyntheticEvent,
  Pressable,
  ScrollView,
  StyleSheet,
  Text,
  View,
  useWindowDimensions,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { ScreenStackHeaderRightView, ScreenStackItem } from "react-native-screens";

import { navigator } from "./client";
import { End, Ends } from "./end";
import {
  corner,
  ground,
  ios,
  palettes,
  space,
  text,
  usePalette,
  useScheme,
  type Palette,
} from "./theme";
import { IconButton } from "./ui";

/** The {@link End} of a ScrollView, and the handlers that keep it measured from the view's events. */
function useEnd() {
  const [end] = useState(() => new End());
  const at = useRef({ offset: 0, visible: 0, content: 0 });
  const measure = (next: Partial<typeof at.current>): void => {
    at.current = { ...at.current, ...next };
    end.measure(at.current.offset, at.current.visible, at.current.content);
  };
  const scrolled = ({ nativeEvent }: NativeSyntheticEvent<NativeScrollEvent>): void =>
    measure({
      offset: nativeEvent.contentOffset.y,
      visible: nativeEvent.layoutMeasurement.height,
      content: nativeEvent.contentSize.height,
    });
  return {
    end,
    scroll: {
      onLayout: (event: LayoutChangeEvent) => measure({ visible: event.nativeEvent.layout.height }),
      onContentSizeChange: (_: number, content: number) => measure({ content }),
      onScrollEndDrag: scrolled,
      onMomentumScrollEnd: scrolled,
    },
  };
}

/**
 * A screen pushed over the workspace. iOS: the navigation bar's large title, its back button and
 * edge swipe. Android: a Material top app bar with its back arrow and the system back, the title
 * at headline size under it. `subtitle` says the screen's state in a line under the title; `bar`
 * replaces iOS's header items (a search bar), and `field` is Android's search field, which takes
 * the top app bar's place and the headline's. `list` is a long list the screen scrolls as one
 * `FlatList`, which mounts the rows in view only, its head and `children` above its rows.
 */
export function Pushed<Item>({
  screen,
  title,
  subtitle,
  children,
  actions,
  bar,
  field,
  scrolls = true,
  list,
}: {
  screen: string;
  title: string;
  subtitle?: string;
  children: ReactNode;
  actions?: ReactNode;
  bar?: ReactNode;
  field?: ReactNode;
  scrolls?: boolean;
  list?: Pick<
    FlatListProps<Item>,
    "data" | "keyExtractor" | "renderItem" | "ItemSeparatorComponent" | "ListFooterComponent"
  > & { onEnd: () => void };
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const { end, scroll } = useEnd();
  const head = ios ? (
    subtitle === undefined ? null : (
      <Text style={[text.subhead, styles.subtitle]}>{subtitle}</Text>
    )
  ) : field !== undefined ? null : (
    <View style={styles.headline}>
      <Text accessibilityRole="header" style={[text.large, styles.ink]}>
        {title}
      </Text>
      {subtitle === undefined ? null : <Text style={[text.subhead, styles.muted]}>{subtitle}</Text>}
    </View>
  );
  return (
    <ScreenStackItem
      contentStyle={styles.ground}
      headerConfig={
        ios
          ? {
              title,
              largeTitle: true,
              largeTitleBackgroundColor: ground(colors),
              largeTitleHideShadow: true,
              backgroundColor: ground(colors),
              color: colors.content.primary,
              titleColor: colors.content.primary,
              largeTitleColor: colors.content.primary,
              hideShadow: true,
              children:
                bar ??
                (actions === undefined ? undefined : (
                  <ScreenStackHeaderRightView>
                    <View style={styles.actions}>{actions}</View>
                  </ScreenStackHeaderRightView>
                )),
            }
          : { hidden: true }
      }
      onDismissed={() => navigator.dismissed(screen)}
      screenId={screen}
    >
      {ios ? null : (
        <TopBar field={field} onBack={() => navigator.dismissed(screen)} top={insets.top}>
          {actions}
        </TopBar>
      )}
      {list !== undefined ? (
        <FlatList
          {...list}
          contentContainerStyle={{ paddingBottom: insets.bottom + space.xxxl }}
          contentInsetAdjustmentBehavior="automatic"
          keyboardShouldPersistTaps="handled"
          ListHeaderComponentStyle={styles.content}
          ListHeaderComponent={
            <>
              {head}
              {children}
            </>
          }
          onEndReached={list.onEnd}
          style={styles.ground}
        />
      ) : scrolls ? (
        <ScrollView
          {...scroll}
          contentContainerStyle={[styles.content, { paddingBottom: insets.bottom + space.xxxl }]}
          contentInsetAdjustmentBehavior="automatic"
          keyboardShouldPersistTaps="handled"
          style={styles.ground}
        >
          {head}
          <Ends.Provider value={end}>{children}</Ends.Provider>
        </ScrollView>
      ) : (
        <>
          {head}
          {children}
        </>
      )}
    </ScreenStackItem>
  );
}

/**
 * Material's small top app bar: the back arrow (or a close) leading, actions trailing, and between
 * them the title or a `field` in its place.
 */
export function TopBar({
  onBack,
  top,
  close = false,
  title,
  field,
  children,
}: {
  onBack: () => void;
  top: number;
  close?: boolean;
  title?: string;
  field?: ReactNode;
  children?: ReactNode;
}) {
  const styles = sheets[useScheme()];
  return (
    <View style={[styles.topBar, { paddingTop: top }]}>
      <IconButton
        glyph={close ? "close" : "back"}
        label={close ? "Close" : "Back"}
        onPress={onBack}
        size={24}
      />
      {field === undefined ? (
        <Text numberOfLines={1} style={[text.body, styles.topTitle]}>
          {title ?? ""}
        </Text>
      ) : (
        <View style={styles.topField}>{field}</View>
      )}
      <View style={styles.actions}>{children}</View>
    </View>
  );
}

/**
 * A sheet over the screen that opened it: iOS's sheet with its grabber and detents on the sheet
 * base; Android's modal bottom sheet, or with `full` a full-screen dialog, Material's container for
 * a task with a list. A `title` heads it as the platform does: Cancel, the title and the one
 * action on iOS; a close, the title and the action on Android. `detents` are iOS's: Android's
 * native sheet lays its content out at its highest detent and lifts it over the keyboard by no
 * more than the room above that detent, so with any lower one the `footer` lies out of view. It
 * rests at Material's one partial height, where the footer shows and rises with the keyboard.
 * `done` is iOS's Done: a Material bottom sheet closes by its drag or its scrim. iOS's native sheet
 * sizes and places a ScrollView that is its content's direct child over whatever sits beside it,
 * so the head stays a view of its own and the scroll and the footer share one body; that sheet
 * moves for no keyboard, so the body takes the part of it the keyboard covers as padding. The
 * keyboard's height measures that part: a sheet's own layout starts at its top, never at its place
 * in the window, so a measure in the window says nothing about where the keyboard falls on it.
 */
export function Sheet({
  screen,
  title,
  action,
  children,
  footer,
  full = false,
  done = false,
  detents = [0.62, 1],
}: {
  screen: string;
  title?: string;
  action?: { label: string; disabled?: boolean; run: () => void };
  children: ReactNode;
  footer?: ReactNode;
  full?: boolean;
  done?: boolean;
  detents?: number[];
}) {
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const close = () => navigator.dismissed(screen);
  const dialog = full && !ios;
  const { end, scroll } = useEnd();
  const window = useWindowDimensions();
  const [keyboard, setKeyboard] = useState(0);
  const [width, setWidth] = useState(0);
  useEffect(() => {
    if (!ios) return;
    const shown = Keyboard.addListener("keyboardWillShow", (event) => {
      Keyboard.scheduleLayoutAnimation(event);
      setKeyboard(event.endCoordinates.height);
    });
    const hidden = Keyboard.addListener("keyboardWillHide", (event) => {
      Keyboard.scheduleLayoutAnimation(event);
      setKeyboard(0);
    });
    return () => {
      shown.remove();
      hidden.remove();
    };
  }, []);
  // An edge-attached sheet (a phone's) ends at the window's foot, under the keyboard; a floating
  // form sheet (an iPad's) is one UIKit moves clear of the keyboard itself.
  const covered = width === window.width ? Math.max(0, keyboard - insets.bottom) : 0;

  return (
    <ScreenStackItem
      contentStyle={dialog ? styles.dialog : styles.sheet}
      headerConfig={{ hidden: true }}
      onDismissed={close}
      screenId={screen}
      sheetAllowedDetents={ios ? detents : "medium"}
      sheetCornerRadius={corner.sheet}
      sheetGrabberVisible
      stackPresentation={dialog ? "fullScreenModal" : "formSheet"}
    >
      {title === undefined ? null : dialog ? (
        <TopBar close onBack={close} title={title} top={insets.top}>
          {action === undefined ? null : <Action {...action} />}
        </TopBar>
      ) : (
        <View collapsable={false} style={styles.sheetHead}>
          <View style={styles.sheetLead}>
            {ios && !done ? (
              <Pressable accessibilityRole="button" hitSlop={10} onPress={close}>
                <Text numberOfLines={1} style={[text.body, styles.ink]}>
                  Cancel
                </Text>
              </Pressable>
            ) : null}
          </View>
          <Text accessibilityRole="header" numberOfLines={1} style={[text.body, styles.sheetTitle]}>
            {title}
          </Text>
          <View style={styles.sheetAction}>
            {action !== undefined ? (
              <Action {...action} />
            ) : done && ios ? (
              <Action label="Done" run={close} />
            ) : null}
          </View>
        </View>
      )}
      <View
        onLayout={(event) => setWidth(event.nativeEvent.layout.width)}
        style={[styles.sheetBody, { paddingBottom: covered }]}
      >
        <ScrollView
          {...scroll}
          contentContainerStyle={[styles.sheetContent, { paddingBottom: insets.bottom + space.xl }]}
          keyboardShouldPersistTaps="handled"
          nestedScrollEnabled
          style={dialog ? styles.dialog : styles.sheet}
        >
          <Ends.Provider value={end}>{children}</Ends.Provider>
        </ScrollView>
        {footer}
      </View>
    </ScreenStackItem>
  );
}

function Action({
  label,
  disabled = false,
  run,
}: {
  label: string;
  disabled?: boolean;
  run: () => void;
}) {
  const styles = sheets[useScheme()];
  return (
    <Pressable accessibilityRole="button" disabled={disabled} hitSlop={10} onPress={run}>
      <Text style={[text.button, styles.ink, disabled && styles.off]}>{label}</Text>
    </Pressable>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    ground: { flex: 1, backgroundColor: ground(colors) },
    content: { gap: space.xs },
    ink: { color: colors.content.primary },
    muted: { color: colors.content.secondary },
    off: { color: colors.content.secondary, opacity: 0.6 },
    subtitle: {
      paddingHorizontal: space.xl,
      paddingBottom: space.sm,
      color: colors.content.secondary,
    },
    headline: {
      gap: space.sm,
      paddingHorizontal: space.xl,
      paddingTop: space.sm,
      paddingBottom: space.md,
    },
    actions: { flexDirection: "row", alignItems: "center", gap: space.lg },
    topBar: {
      minHeight: 64,
      paddingHorizontal: space.xs,
      flexDirection: "row",
      alignItems: "center",
      gap: space.xs,
      backgroundColor: ground(colors),
    },
    topTitle: { flex: 1, color: colors.content.primary, fontWeight: "500" },
    topField: { flex: 1 },
    sheet: {
      flex: 1,
      backgroundColor: ios ? colors.background.tertiary : colors.background.secondary,
    },
    dialog: { flex: 1, backgroundColor: colors.background.secondary },
    sheetHead: {
      minHeight: 44,
      marginTop: space.lg,
      paddingHorizontal: space.lg,
      flexDirection: "row",
      alignItems: "center",
      gap: space.sm,
    },
    sheetLead: { flex: 1, alignItems: "flex-start" },
    // The sides share what the title leaves equally, so it stays centred on the sheet.
    sheetTitle: {
      flexShrink: 1,
      maxWidth: "50%",
      textAlign: "center",
      fontWeight: "600",
      color: colors.content.primary,
    },
    sheetAction: { flex: 1, alignItems: "flex-end" },
    sheetBody: { flex: 1 },
    sheetContent: { gap: space.xs, paddingTop: space.sm },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
