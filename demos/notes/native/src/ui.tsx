import * as Haptics from "expo-haptics";
import type { PaginationStatus } from "convex/react";
import { Children, Fragment, useContext, useEffect, useState, type ReactNode } from "react";
import {
  ActivityIndicator,
  Pressable,
  StyleSheet,
  Text,
  TextInput,
  View,
  type TextInputProps,
} from "react-native";

import { said, type Failure } from "../../lib/failure";
import { Ends } from "./end";
import { Icon, type Sense } from "./icon";
import {
  caret,
  corner,
  icon,
  ios,
  layout,
  mono,
  palettes,
  space,
  text,
  touch,
  usePalette,
  useScheme,
  type Palette,
} from "./theme";

/**
 * A button. `primary` is the region's one action, filled in ink; `secondary` stands beside it
 * (paper on iOS, outlined on Android); `tonal` is Material's quiet fill; `plain` is its words alone.
 */
export function Button({
  label,
  onPress,
  kind = "primary",
  glyph,
  busy = false,
  disabled = false,
}: {
  label: string;
  onPress: () => void;
  /** `brand` is the app icon's orange, the sign-in's one action. */
  kind?: "primary" | "brand" | "secondary" | "tonal" | "plain";
  glyph?: Sense;
  busy?: boolean;
  disabled?: boolean;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const off = disabled && !busy;
  const ink = off
    ? colors.content.disabled
    : kind === "primary"
      ? colors.content.onAccent
      : kind === "brand"
        ? colors.brand.content
        : colors.content.primary;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ disabled: disabled || busy, busy }}
      android_ripple={{ color: colors.background.hover }}
      disabled={disabled || busy}
      onPress={() => {
        if (ios) void Haptics.selectionAsync();
        onPress();
      }}
      style={({ pressed }) => [
        styles.button,
        styles[kind],
        ios && pressed && styles.pressed,
        off && kind !== "secondary" && kind !== "plain" && styles.off,
        busy && styles.busy,
      ]}
    >
      {/* The label keeps its place while busy, so the button never changes size. */}
      <View style={[styles.label, busy && styles.hidden]}>
        {glyph === undefined ? null : <Icon color={ink} medium name={glyph} size={icon.md} />}
        <Text style={[text.button, { color: ink }, kind === "plain" && ios && styles.plainLabel]}>
          {label}
        </Text>
      </View>
      {busy ? <ActivityIndicator color={ink} size="small" style={styles.spinner} /> : null}
    </Pressable>
  );
}

/**
 * A region with nothing in it: what it is, a line on what fills it, and its actions side by side,
 * all from the leading edge, as Swift's and Android's are.
 */
export function Empty({
  title,
  body,
  failure,
  children,
}: {
  title: string;
  body?: string;
  /** The failure `body` says, whose typed code an unsaid one shows under Details. */
  failure?: Failure;
  children?: ReactNode;
}) {
  const styles = sheets[useScheme()];
  return (
    <View style={styles.empty}>
      <Text style={[text.body, styles.emptyTitle]}>{title}</Text>
      {body === undefined ? null : <Text style={[text.subhead, styles.muted]}>{body}</Text>}
      {failure?.kind === "unsaid" ? <Details code={failure.code} /> : null}
      {children === undefined ? null : <View style={styles.emptyAction}>{children}</View>}
    </View>
  );
}

/**
 * A region waiting on its read: one native indicator from the first frame, never a row-shaped
 * stand-in that later swaps (principles.Deterministic).
 */
export function Loading() {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  return (
    <View style={styles.loading}>
      <ActivityIndicator color={colors.content.secondary} />
    </View>
  );
}

/** What went wrong and how to fix it, in words, with the one action that answers it. */
export function Banner({
  failure,
  action,
  onPress,
}: {
  failure: Failure;
  action?: string;
  onPress?: () => void;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  return (
    <View accessibilityRole="alert" style={styles.banner}>
      <View style={styles.flex}>
        <Text style={[text.subhead, { color: colors.content.error }]}>{said(failure)}</Text>
        {failure.kind === "unsaid" ? <Details code={failure.code} /> : null}
      </View>
      {action !== undefined && onPress !== undefined ? (
        <Pressable accessibilityRole="button" hitSlop={10} onPress={onPress}>
          <Text style={[text.subhead, styles.strong]}>{action}</Text>
        </Pressable>
      ) : null}
    </View>
  );
}

/** An unsaid failure's typed code, behind a disclosure. */
export function Details({ code }: { code: string | undefined }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const [open, setOpen] = useState(false);
  return (
    <View>
      <Pressable
        accessibilityRole="button"
        accessibilityState={{ expanded: open }}
        hitSlop={8}
        onPress={() => setOpen(!open)}
        style={styles.details}
      >
        <Text style={[text.footnote, styles.muted]}>Details</Text>
        <View style={open ? styles.turned : null}>
          <Icon color={colors.content.secondary} medium name="disclosure" size={11} />
        </View>
      </Pressable>
      {open ? (
        <Text selectable style={[text.footnote, styles.muted, styles.code]}>
          {code ?? "No code"}
        </Text>
      ) : null}
    </View>
  );
}

/** A group's header in sentence case, and what trails it. */
export function Section({ title, children }: { title: string; children?: ReactNode }) {
  const styles = sheets[useScheme()];
  return (
    <View style={styles.section}>
      <Text
        accessibilityRole="header"
        numberOfLines={1}
        style={[text.section, styles.sectionTitle]}
      >
        {title}
      </Text>
      {children === undefined ? null : <View style={styles.sectionActions}>{children}</View>}
    </View>
  );
}

/**
 * The break between two groups with no header: room on iOS, where each group is a card, and a
 * full-width divider on Android, where a group is flat rows and room alone reads as a hole.
 */
export function Gap() {
  const styles = sheets[useScheme()];
  return <View style={styles.gap} />;
}

/** The note under a group: what it means, at the footnote's size. */
export function Footnote({ children }: { children: ReactNode }) {
  const styles = sheets[useScheme()];
  return <Text style={[text.footnote, styles.muted, styles.footnote]}>{children}</Text>;
}

/** A button carrying one icon, at least the platform's touch target. */
export function IconButton({
  glyph,
  label,
  onPress,
  color,
  size = icon.lg,
}: {
  glyph: Sense;
  label: string;
  onPress: () => void;
  color?: string;
  size?: number;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  return (
    <Pressable
      accessibilityLabel={label}
      accessibilityRole="button"
      android_ripple={{ color: colors.background.hover, borderless: true, radius: touch / 2 }}
      hitSlop={(touch - 36) / 2}
      onPress={onPress}
      style={({ pressed }) => [styles.iconButton, ios && pressed && styles.pressed]}
    >
      <Icon color={color ?? colors.content.primary} name={glyph} size={size} />
    </Pressable>
  );
}

/**
 * What closes a paginated list at its scroll's end: reads the next page once the scroll shows its
 * end ({@link Ends}), and says so while it loads.
 */
export function Further({ status, onMore }: { status: PaginationStatus; onMore: () => void }) {
  const end = useContext(Ends);
  useEffect(() => {
    if (end === undefined || status !== "CanLoadMore") return;
    return end.hold(onMore);
  }, [end, status, onMore]);
  return status === "LoadingMore" ? <Row title="Loading…" /> : null;
}

/**
 * One row: an inset-grouped cell on iOS, its value and chevron trailing; a Material 3 list item on
 * Android, its supporting text under it. `leading` holds a mark or an avatar.
 */
export function Row({
  title,
  context,
  detail,
  value,
  emoji,
  depth = 0,
  leading,
  trailing,
  chevron = false,
  strong = false,
  destructive = false,
  selected = false,
  onPress,
  onLongPress,
}: {
  title: string;
  /** A line under the title, such as a refused card's page; `""` keeps the line's height. */
  context?: string;
  detail?: ReactNode;
  value?: string;
  emoji?: string;
  depth?: number;
  leading?: ReactNode;
  trailing?: ReactNode;
  chevron?: boolean;
  strong?: boolean;
  destructive?: boolean;
  selected?: boolean;
  onPress?: () => void;
  onLongPress?: () => void;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  return (
    <Pressable
      accessibilityRole={onPress === undefined ? undefined : "button"}
      accessibilityState={{ selected }}
      android_ripple={onPress === undefined ? undefined : { color: colors.background.hover }}
      delayLongPress={350}
      disabled={onPress === undefined && onLongPress === undefined}
      onLongPress={
        onLongPress === undefined
          ? undefined
          : () => {
              void Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Medium);
              onLongPress();
            }
      }
      onPress={onPress}
      style={({ pressed }) => [
        styles.row,
        detail !== undefined && styles.rowTwo,
        { paddingLeft: (ios ? space.lg : space.xl) + depth * layout.indent },
        selected && styles.selected,
        ios && pressed && styles.rowPressed,
      ]}
    >
      {leading === undefined ? null : <View style={styles.leading}>{leading}</View>}
      {emoji === undefined ? null : <Text style={styles.emoji}>{emoji}</Text>}
      <View style={styles.flex}>
        <Text
          numberOfLines={2}
          style={[
            text.body,
            styles.title,
            strong && styles.strong,
            destructive && { color: colors.content.error },
          ]}
        >
          {title}
        </Text>
        {context === undefined ? null : (
          <Text numberOfLines={1} style={[text.subhead, styles.title]}>
            {context === "" ? " " : context}
          </Text>
        )}
        {detail === undefined ? null : (
          <Text numberOfLines={3} style={[text.subhead, styles.muted]}>
            {detail}
          </Text>
        )}
      </View>
      {value === undefined ? null : (
        <Text numberOfLines={1} style={[ios ? text.body : text.subhead, styles.muted]}>
          {value}
        </Text>
      )}
      {trailing}
      {chevron && ios ? <Chevron /> : null}
    </Pressable>
  );
}

/** The chevron trailing an iOS row that opens more. */
export function Chevron() {
  const colors = usePalette();
  return <Icon color={colors.content.tertiary} medium name="disclosure" size={13} />;
}

/**
 * A grouped list: an inset group of paper on iOS, its rows ruled by hairlines inside it only; a
 * flat Material list on Android. `inset` is where a rule starts past a row's leading mark.
 */
export function Group({ children, inset = 0 }: { children: ReactNode; inset?: number }) {
  const styles = sheets[useScheme()];
  const rows = Children.toArray(children);
  if (!ios) return <View>{rows}</View>;
  return (
    <View style={styles.group}>
      {rows.map((row, at) => (
        <Fragment key={at}>
          {at === 0 ? null : <View style={[styles.rule, { marginLeft: space.lg + inset }]} />}
          {row}
        </Fragment>
      ))}
    </View>
  );
}

/**
 * One row of a {@link Group} that a list mounts a row at a time (a `FlatList`'s item): the group's
 * paper on iOS, rounded at the top on the first row and at the bottom on the last; Android's flat
 * list item as it is.
 */
export function Cell({
  first,
  last,
  children,
}: {
  first: boolean;
  last: boolean;
  children: ReactNode;
}) {
  const styles = sheets[useScheme()];
  if (!ios) return <View>{children}</View>;
  return (
    <View style={[styles.cell, first ? styles.first : null, last ? styles.last : null]}>
      {children}
    </View>
  );
}

/** The hairline between two {@link Cell}s, on the group's paper on iOS; none on Android. */
export function Rule() {
  const styles = sheets[useScheme()];
  if (!ios) return null;
  return (
    <View style={styles.cell}>
      <View style={[styles.rule, { marginLeft: space.lg }]} />
    </View>
  );
}

/** A text field: filled paper on iOS's grouped page, Material 3's filled field on Android. */
export function Field(props: TextInputProps) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  return (
    <TextInput
      placeholderTextColor={colors.content.secondary}
      {...caret(colors)}
      underlineColorAndroid="transparent"
      {...props}
      style={[text.body, styles.field, props.style]}
    />
  );
}

/** A screen's prose: the subhead in graphite. */
export function Prose({ children, center = false }: { children: ReactNode; center?: boolean }) {
  const styles = sheets[useScheme()];
  return <Text style={[text.subhead, styles.muted, center && styles.center]}>{children}</Text>;
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    flex: { flex: 1 },
    center: { textAlign: "center" },
    muted: { color: colors.content.secondary },
    strong: { fontWeight: "600", color: colors.content.primary },
    details: { flexDirection: "row", alignItems: "center", gap: space.xs, marginTop: space.xs },
    turned: { transform: [{ rotate: "90deg" }] },
    code: { fontFamily: mono },
    title: { color: colors.content.primary },
    button: {
      minHeight: ios ? 50 : 48,
      paddingHorizontal: space.xl,
      paddingVertical: space.sm,
      flexDirection: "row",
      alignItems: "center",
      justifyContent: "center",
      gap: space.sm,
      overflow: "hidden",
      borderRadius: corner.button,
      borderCurve: "continuous",
    },
    primary: { backgroundColor: colors.accent.base },
    brand: { backgroundColor: colors.brand.base, borderRadius: 999 },
    secondary: ios
      ? { backgroundColor: colors.background.secondary }
      : { borderWidth: 1, borderColor: colors.line.emphasis },
    tonal: { backgroundColor: colors.background.primary },
    plain: { minHeight: touch },
    plainLabel: { fontWeight: "400" },
    label: { flexDirection: "row", alignItems: "center", gap: space.sm },
    hidden: { opacity: 0 },
    spinner: { position: "absolute" },
    pressed: { opacity: 0.6 },
    off: { backgroundColor: colors.background.selected },
    busy: { opacity: 0.7 },
    empty: {
      flexGrow: 1,
      alignItems: "flex-start",
      justifyContent: "center",
      gap: space.xs,
      paddingHorizontal: space.xxl,
      paddingVertical: space.xxxl,
    },
    emptyTitle: { fontWeight: "600", color: colors.content.primary },
    emptyAction: { marginTop: space.lg, flexDirection: "row", alignItems: "center", gap: space.sm },
    loading: {
      flexGrow: 1,
      minHeight: 120,
      alignItems: "center",
      justifyContent: "center",
    },
    banner: {
      flexDirection: "row",
      alignItems: "flex-start",
      gap: space.md,
      marginHorizontal: space.lg,
      paddingVertical: space.md,
      paddingHorizontal: space.lg,
      backgroundColor: ios ? colors.background.secondary : colors.background.primary,
      borderRadius: corner.card,
      borderCurve: "continuous",
    },
    section: {
      paddingTop: ios ? 22 : space.lg,
      paddingBottom: ios ? space.sm : space.xs,
      paddingHorizontal: space.xl,
      flexDirection: "row",
      alignItems: "center",
    },
    sectionTitle: { flex: 1, color: ios ? colors.content.primary : colors.content.secondary },
    sectionActions: { flexDirection: "row", alignItems: "center", gap: space.md },
    footnote: { paddingTop: space.sm, paddingHorizontal: ios ? space.xxxl : space.xl },
    iconButton: {
      width: 36,
      height: 36,
      alignItems: "center",
      justifyContent: "center",
      borderRadius: 18,
    },
    row: {
      minHeight: ios ? 52 : 56,
      paddingRight: ios ? space.lg : space.xxl,
      paddingVertical: space.sm,
      flexDirection: "row",
      alignItems: "center",
      gap: ios ? space.md : space.lg,
    },
    rowTwo: { minHeight: ios ? 60 : 72, paddingVertical: ios ? 11 : space.sm },
    selected: { backgroundColor: colors.background.selected },
    rowPressed: { backgroundColor: colors.background.hover },
    leading: { minWidth: 28, alignItems: "center", justifyContent: "center" },
    emoji: { fontSize: 18 },
    group: {
      marginHorizontal: space.lg,
      overflow: "hidden",
      backgroundColor: colors.background.secondary,
      borderRadius: corner.group,
      borderCurve: "continuous",
    },
    rule: { height: StyleSheet.hairlineWidth, backgroundColor: colors.line.standard },
    cell: {
      marginHorizontal: space.lg,
      overflow: "hidden",
      backgroundColor: colors.background.secondary,
    },
    first: {
      borderTopLeftRadius: corner.group,
      borderTopRightRadius: corner.group,
      borderCurve: "continuous",
    },
    last: {
      borderBottomLeftRadius: corner.group,
      borderBottomRightRadius: corner.group,
      borderCurve: "continuous",
    },
    gap: ios
      ? { height: space.xl }
      : {
          height: StyleSheet.hairlineWidth,
          marginVertical: space.sm,
          backgroundColor: colors.line.standard,
        },
    field: ios
      ? {
          minHeight: 44,
          paddingHorizontal: 14,
          paddingVertical: 11,
          color: colors.content.primary,
          backgroundColor: colors.background.secondary,
          borderRadius: corner.field,
          borderCurve: "continuous",
        }
      : {
          minHeight: 56,
          paddingHorizontal: space.lg,
          color: colors.content.primary,
          backgroundColor: colors.background.primary,
          borderTopLeftRadius: corner.field,
          borderTopRightRadius: corner.field,
          borderBottomWidth: 1,
          borderBottomColor: colors.content.secondary,
        },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
