import * as Haptics from "expo-haptics";
import type { ReactNode } from "react";
import {
  ActivityIndicator,
  Pressable,
  StyleSheet,
  Text,
  TextInput,
  View,
  type TextInputProps,
} from "react-native";

import { Icon, type Meaning } from "./icon";
import {
  icon,
  ios,
  layout,
  palettes,
  radius,
  space,
  touch,
  type,
  usePalette,
  useScheme,
  type Palette,
} from "./theme";

/** The one primary action of a region, a secondary one beside it, or a destructive one. */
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
  kind?: "primary" | "secondary" | "destructive";
  glyph?: Meaning;
  busy?: boolean;
  disabled?: boolean;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const ink =
    kind === "primary"
      ? colors.content.onAccent
      : kind === "destructive"
        ? colors.content.error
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
        kind === "primary" ? styles.primary : styles.secondary,
        ios && pressed && (kind === "primary" ? styles.primaryPressed : styles.pressed),
        (disabled || busy) && styles.disabled,
      ]}
    >
      {busy ? (
        <ActivityIndicator color={ink} size="small" />
      ) : glyph === undefined ? null : (
        <Icon color={ink} medium name={glyph} size={icon.md} />
      )}
      <Text style={[styles.buttonLabel, { color: ink }]}>{label}</Text>
    </Pressable>
  );
}

/** A region with nothing in it (§8.7 Empty): its meaning's icon, what it is, and one action. */
export function Empty({
  glyph,
  title,
  body,
  children,
}: {
  glyph: Meaning;
  title: string;
  body: string;
  children?: ReactNode;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  return (
    <View style={styles.empty}>
      <Icon color={colors.content.tertiary} name={glyph} size={32} />
      <Text style={styles.emptyTitle}>{title}</Text>
      <Text style={styles.emptyBody}>{body}</Text>
      {children}
    </View>
  );
}

/**
 * A region waiting on its read: one native indicator from the first frame, never a row-shaped
 * stand-in that later swaps (Principle 4).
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

/** A typed failure, inline, with the one action that answers it. */
export function Banner({
  message,
  action,
  onPress,
}: {
  message: string;
  action?: string;
  onPress?: () => void;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  return (
    <View accessibilityRole="alert" style={styles.banner}>
      <Icon color={colors.content.error} name="refused" size={icon.sm} />
      <Text selectable style={styles.bannerText}>
        {message}
      </Text>
      {action !== undefined && onPress !== undefined ? (
        <Pressable accessibilityRole="button" hitSlop={8} onPress={onPress}>
          <Text style={styles.bannerAction}>{action}</Text>
        </Pressable>
      ) : null}
    </View>
  );
}

/** A section's name, sentence case in caption, and its trailing action. */
export function Section({
  title,
  leading,
  children,
}: {
  title: string;
  leading?: ReactNode;
  children?: ReactNode;
}) {
  const styles = sheets[useScheme()];
  return (
    <View style={styles.section}>
      {leading === undefined ? null : <View style={styles.sectionLeading}>{leading}</View>}
      <Text accessibilityRole="header" style={styles.sectionTitle}>
        {title}
      </Text>
      <View style={styles.sectionActions}>{children}</View>
    </View>
  );
}

/** A small round button carrying one icon, at least the platform's touch target. */
export function IconButton({
  glyph,
  label,
  onPress,
  color,
  size = icon.lg,
}: {
  glyph: Meaning;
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
      hitSlop={(touch - 32) / 2}
      onPress={onPress}
      style={({ pressed }) => [styles.iconButton, ios && pressed && styles.pressed]}
    >
      <Icon color={color ?? colors.content.secondary} name={glyph} size={size} />
    </Pressable>
  );
}

/** One row of a list: its icon, its name, a detail under it, and what trails it. */
export function Row({
  glyph,
  emoji,
  title,
  detail,
  depth = 0,
  onPress,
  onLongPress,
  selected = false,
  tint,
  leading,
  trailing,
}: {
  glyph?: Meaning;
  emoji?: string;
  title: string;
  detail?: string;
  depth?: number;
  onPress?: () => void;
  onLongPress?: () => void;
  selected?: boolean;
  tint?: string;
  leading?: ReactNode;
  trailing?: ReactNode;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ selected }}
      android_ripple={{ color: colors.background.hover }}
      delayLongPress={350}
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
        { paddingLeft: space.lg + depth * layout.indent },
        selected && styles.selected,
        ios && pressed && styles.rowPressed,
      ]}
    >
      {leading}
      {emoji !== undefined ? (
        <Text style={styles.emoji}>{emoji}</Text>
      ) : glyph !== undefined ? (
        <Icon color={tint ?? colors.content.secondary} name={glyph} size={icon.md} />
      ) : null}
      <View style={styles.rowCopy}>
        <Text numberOfLines={1} style={styles.rowTitle}>
          {title}
        </Text>
        {detail === undefined ? null : (
          <Text numberOfLines={1} style={styles.rowDetail}>
            {detail}
          </Text>
        )}
      </View>
      {trailing}
    </Pressable>
  );
}

/** A grouped list: an inset rounded card on iOS, a flat Material list on Android. */
export function Group({ children }: { children: ReactNode }) {
  const styles = sheets[useScheme()];
  return <View style={styles.group}>{children}</View>;
}

/** A chip: a tag on its wash, or a state badge in its status color. */
export function Chip({
  label,
  glyph,
  color,
  fill,
  onPress,
}: {
  label: string;
  glyph?: Meaning;
  color?: string;
  fill?: string;
  onPress?: () => void;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const ink = color ?? colors.content.secondary;
  return (
    <Pressable
      accessibilityRole={onPress === undefined ? "text" : "button"}
      disabled={onPress === undefined}
      onPress={onPress}
      style={[styles.chip, { backgroundColor: fill ?? colors.wash.gray }]}
    >
      {glyph === undefined ? null : <Icon color={ink} name={glyph} size={icon.sm - 2} />}
      <Text style={[styles.chipLabel, { color: ink }]}>{label}</Text>
    </Pressable>
  );
}

/** A text field on the inset surface. */
export function Field(props: TextInputProps) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  return (
    <TextInput
      cursorColor={colors.accent.base}
      placeholderTextColor={colors.content.tertiary}
      selectionColor={colors.accent.base}
      underlineColorAndroid="transparent"
      {...props}
      style={[styles.field, props.style]}
    />
  );
}

/** A screen's prose: interface body text in the secondary ink. */
export function Prose({ children, center = false }: { children: ReactNode; center?: boolean }) {
  const styles = sheets[useScheme()];
  return <Text style={[styles.prose, center && styles.center]}>{children}</Text>;
}

/** A sheet or dialog's title. */
export function Title({ children }: { children: ReactNode }) {
  const styles = sheets[useScheme()];
  return (
    <Text accessibilityRole="header" style={styles.title}>
      {children}
    </Text>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    button: {
      minHeight: touch,
      paddingHorizontal: space.xl,
      flexDirection: "row",
      alignItems: "center",
      justifyContent: "center",
      gap: space.sm,
      overflow: "hidden",
      borderRadius: ios ? radius.small : radius.pill,
      borderCurve: "continuous",
    },
    primary: { backgroundColor: colors.accent.base },
    primaryPressed: { backgroundColor: colors.accent.pressed },
    secondary: {
      backgroundColor: colors.background.secondary,
      borderWidth: StyleSheet.hairlineWidth,
      borderColor: colors.line.standard,
    },
    pressed: { opacity: 0.6 },
    disabled: { opacity: 0.45 },
    buttonLabel: {
      fontFamily: type.family,
      fontSize: type.size.label,
      fontWeight: "600",
    },
    empty: {
      flexGrow: 1,
      alignItems: "center",
      justifyContent: "center",
      gap: space.sm,
      paddingHorizontal: space.xxl,
      paddingVertical: space.xxxl,
    },
    emptyTitle: {
      marginTop: space.sm,
      fontFamily: type.family,
      fontSize: type.size.headline,
      fontWeight: "600",
      color: colors.content.primary,
      textAlign: "center",
    },
    emptyBody: {
      maxWidth: 320,
      marginBottom: space.sm,
      fontFamily: type.family,
      fontSize: type.size.body,
      lineHeight: type.size.body * type.leading.body,
      color: colors.content.secondary,
      textAlign: "center",
    },
    loading: {
      flexGrow: 1,
      minHeight: 120,
      alignItems: "center",
      justifyContent: "center",
    },
    banner: {
      flexDirection: "row",
      alignItems: "center",
      gap: space.sm,
      padding: space.md,
      backgroundColor: colors.background.error,
      borderRadius: radius.small,
      borderCurve: "continuous",
    },
    bannerText: {
      flex: 1,
      fontFamily: type.family,
      fontSize: type.size.footnote,
      lineHeight: type.size.footnote * type.leading.body,
      color: colors.content.error,
    },
    bannerAction: {
      fontFamily: type.family,
      fontSize: type.size.footnote,
      fontWeight: "600",
      color: colors.content.error,
    },
    section: {
      minHeight: 32,
      paddingLeft: space.lg,
      paddingRight: space.sm,
      paddingTop: space.lg,
      flexDirection: "row",
      alignItems: "center",
    },
    sectionTitle: {
      flex: 1,
      fontFamily: type.family,
      fontSize: type.size.caption,
      fontWeight: "500",
      color: colors.content.tertiary,
    },
    sectionLeading: { marginRight: space.xs + 2 },
    sectionActions: { flexDirection: "row", alignItems: "center", gap: space.xs },
    iconButton: {
      width: 32,
      height: 32,
      alignItems: "center",
      justifyContent: "center",
      borderRadius: radius.pill,
    },
    row: {
      minHeight: touch,
      paddingRight: space.sm,
      flexDirection: "row",
      alignItems: "center",
      gap: space.sm,
    },
    selected: { backgroundColor: colors.background.selected },
    rowPressed: { backgroundColor: colors.background.hover },
    rowCopy: { flex: 1, gap: 2 },
    rowTitle: {
      fontFamily: type.family,
      fontSize: ios ? type.size.body : type.size.label,
      fontWeight: "500",
      color: colors.content.primary,
    },
    rowDetail: {
      fontFamily: type.family,
      fontSize: type.size.footnote,
      color: colors.content.tertiary,
    },
    emoji: { width: icon.md + 2, fontSize: icon.md - 2, textAlign: "center" },
    group: ios
      ? {
          marginHorizontal: space.lg,
          overflow: "hidden",
          backgroundColor: colors.background.secondary,
          borderRadius: radius.medium,
          borderCurve: "continuous",
        }
      : { backgroundColor: colors.background.primary },
    chip: {
      minHeight: 24,
      paddingHorizontal: space.sm + 2,
      flexDirection: "row",
      alignItems: "center",
      gap: space.xs,
      borderRadius: radius.pill,
    },
    chipLabel: {
      fontFamily: type.family,
      fontSize: type.size.caption,
      fontWeight: "500",
    },
    field: {
      minHeight: touch,
      paddingHorizontal: space.md,
      fontFamily: type.family,
      fontSize: type.size.text,
      color: colors.content.primary,
      backgroundColor: colors.background.inset,
      borderRadius: radius.small,
      borderCurve: "continuous",
    },
    prose: {
      fontFamily: type.family,
      fontSize: type.size.body,
      lineHeight: type.size.body * type.leading.body,
      color: colors.content.secondary,
    },
    center: { textAlign: "center" },
    title: {
      fontFamily: type.family,
      fontSize: type.size.title,
      fontWeight: "600",
      color: colors.content.primary,
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
