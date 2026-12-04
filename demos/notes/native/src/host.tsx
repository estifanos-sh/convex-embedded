import { useState, useSyncExternalStore } from "react";
import { Modal, Pressable, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { menus } from "./client";
import { Icon } from "./icon";
import type { Question } from "./menus";
import { icon, palettes, radius, space, type, usePalette, useScheme, type Palette } from "./theme";
import { Field, Row } from "./ui";

/** Android's menus and questions: a Material bottom sheet of actions, and a dialog with a field. */
export function MenuHost() {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const shown = useSyncExternalStore(menus.shown.subscribe, menus.shown.get);
  if (shown === null) return null;
  return (
    <Modal
      animationType="fade"
      onRequestClose={() => menus.dismiss()}
      statusBarTranslucent
      transparent
      visible
    >
      <Pressable
        accessibilityLabel="Close"
        onPress={() => menus.dismiss()}
        style={[styles.scrim, { backgroundColor: colors.background.scrim }]}
      />
      {shown.kind === "menu" ? (
        <View style={[styles.sheet, { paddingBottom: insets.bottom + space.sm }]}>
          <View style={styles.handle} />
          {shown.title === undefined ? null : <Text style={styles.heading}>{shown.title}</Text>}
          {shown.message === undefined ? null : <Text style={styles.message}>{shown.message}</Text>}
          {shown.choices.map((choice) => (
            <Row
              glyph={choice.glyph}
              key={choice.label}
              onPress={() => {
                menus.dismiss();
                choice.run();
              }}
              tint={choice.destructive === true ? colors.content.error : undefined}
              title={choice.label}
            />
          ))}
        </View>
      ) : (
        <Ask question={shown.question} />
      )}
    </Modal>
  );
}

function Ask({ question }: { question: Question }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const [text, setText] = useState("");
  const answer = () => {
    menus.dismiss();
    question.answer(text);
  };
  return (
    <View style={styles.center} pointerEvents="box-none">
      <View style={styles.dialog}>
        <Text style={styles.dialogTitle}>{question.title}</Text>
        {question.message === undefined ? null : (
          <Text style={styles.dialogBody}>{question.message}</Text>
        )}
        <Field
          autoFocus
          onChangeText={setText}
          onSubmitEditing={answer}
          placeholder={question.placeholder}
          value={text}
        />
        <View style={styles.actions}>
          <Pressable accessibilityRole="button" hitSlop={8} onPress={() => menus.dismiss()}>
            <Text style={styles.action}>Cancel</Text>
          </Pressable>
          <Pressable accessibilityRole="button" hitSlop={8} onPress={answer}>
            <Text style={[styles.action, { color: colors.content.accent }]}>{question.action}</Text>
          </Pressable>
        </View>
      </View>
    </View>
  );
}

/** A trailing chevron for a row that opens more. */
export function Chevron() {
  const colors = usePalette();
  return <Icon color={colors.content.tertiary} name="disclosure" size={icon.sm} />;
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    scrim: { ...StyleSheet.absoluteFill },
    sheet: {
      position: "absolute",
      left: 0,
      right: 0,
      bottom: 0,
      paddingTop: space.sm,
      backgroundColor: colors.background.secondary,
      borderTopLeftRadius: radius.large,
      borderTopRightRadius: radius.large,
    },
    handle: {
      alignSelf: "center",
      width: 32,
      height: 4,
      marginBottom: space.sm,
      borderRadius: 2,
      backgroundColor: colors.line.emphasis,
    },
    heading: {
      paddingHorizontal: space.lg,
      paddingVertical: space.sm,
      fontFamily: type.family,
      fontSize: type.size.footnote,
      color: colors.content.tertiary,
    },
    message: {
      marginTop: -space.xs,
      paddingHorizontal: space.lg,
      paddingBottom: space.sm,
      fontFamily: type.family,
      fontSize: type.size.footnote,
      color: colors.content.secondary,
    },
    center: { ...StyleSheet.absoluteFill, alignItems: "center", justifyContent: "center" },
    dialog: {
      width: "86%",
      maxWidth: 420,
      gap: space.lg,
      padding: space.xxl,
      backgroundColor: colors.background.tertiary,
      borderRadius: radius.large,
    },
    dialogTitle: {
      fontFamily: type.family,
      fontSize: type.size.title,
      fontWeight: "600",
      color: colors.content.primary,
    },
    dialogBody: {
      fontFamily: type.family,
      fontSize: type.size.body,
      lineHeight: type.size.body * type.leading.body,
      color: colors.content.secondary,
    },
    actions: { flexDirection: "row", justifyContent: "flex-end", gap: space.xxl },
    action: {
      fontFamily: type.family,
      fontSize: type.size.label,
      fontWeight: "600",
      color: colors.content.secondary,
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
