import { useState, useSyncExternalStore } from "react";
import { Modal, Pressable, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { menus } from "./client";
import { Icon } from "./icon";
import type { Question } from "./menus";
import { corner, palettes, space, text, usePalette, useScheme, type Palette } from "./theme";
import { Field } from "./ui";

/** Android's menus and questions: a Material modal bottom sheet of actions, a dialog with a field. */
export function MenuHost() {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const shown = useSyncExternalStore(menus.shown.subscribe, menus.shown.get);
  if (shown === null) return null;
  const glyphs =
    shown.kind === "menu" && shown.choices.some((choice) => choice.glyph !== undefined);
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
          {shown.title === undefined ? null : (
            <Text style={[text.body, styles.heading]}>{shown.title}</Text>
          )}
          {shown.message === undefined ? null : (
            <Text style={[text.subhead, styles.message]}>{shown.message}</Text>
          )}
          {shown.choices.map((choice) => (
            <Pressable
              accessibilityRole="button"
              android_ripple={{ color: colors.background.hover }}
              key={choice.label}
              onPress={() => {
                menus.dismiss();
                choice.run();
              }}
              style={styles.item}
            >
              {choice.glyph === undefined ? (
                glyphs ? (
                  <View style={styles.glyph} />
                ) : null
              ) : (
                <Icon
                  color={
                    choice.destructive === true ? colors.content.error : colors.content.secondary
                  }
                  name={choice.glyph}
                  size={24}
                />
              )}
              <Text
                style={[
                  text.body,
                  styles.label,
                  choice.destructive === true && { color: colors.content.error },
                ]}
              >
                {choice.label}
              </Text>
            </Pressable>
          ))}
        </View>
      ) : (
        <Ask question={shown.question} />
      )}
    </Modal>
  );
}

function Ask({ question }: { question: Question }) {
  const styles = sheets[useScheme()];
  const [answer, setAnswer] = useState("");
  const submit = () => {
    menus.dismiss();
    question.answer(answer);
  };
  return (
    <View style={styles.center} pointerEvents="box-none">
      <View style={styles.dialog}>
        <Text style={[text.title, styles.label]}>{question.title}</Text>
        {question.message === undefined ? null : (
          <Text style={[text.subhead, styles.message]}>{question.message}</Text>
        )}
        <Field
          autoFocus
          onChangeText={setAnswer}
          onSubmitEditing={submit}
          placeholder={question.placeholder}
          value={answer}
        />
        <View style={styles.actions}>
          <Pressable accessibilityRole="button" hitSlop={8} onPress={() => menus.dismiss()}>
            <Text style={[text.button, styles.label]}>Cancel</Text>
          </Pressable>
          <Pressable accessibilityRole="button" hitSlop={8} onPress={submit}>
            <Text style={[text.button, styles.label]}>{question.action}</Text>
          </Pressable>
        </View>
      </View>
    </View>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    scrim: { ...StyleSheet.absoluteFill },
    sheet: {
      position: "absolute",
      left: 0,
      right: 0,
      bottom: 0,
      paddingTop: space.lg,
      backgroundColor: colors.background.secondary,
      borderTopLeftRadius: corner.sheet,
      borderTopRightRadius: corner.sheet,
    },
    handle: {
      alignSelf: "center",
      width: 32,
      height: 4,
      marginBottom: space.md,
      borderRadius: 2,
      backgroundColor: colors.line.emphasis,
    },
    heading: {
      paddingHorizontal: space.xxl,
      paddingTop: space.xs,
      fontWeight: "500",
      color: colors.content.primary,
    },
    message: {
      paddingHorizontal: space.xxl,
      paddingBottom: space.sm,
      color: colors.content.secondary,
    },
    item: {
      minHeight: 56,
      paddingHorizontal: space.xxl,
      flexDirection: "row",
      alignItems: "center",
      gap: space.lg,
    },
    glyph: { width: 24 },
    label: { color: colors.content.primary },
    center: { ...StyleSheet.absoluteFill, alignItems: "center", justifyContent: "center" },
    dialog: {
      width: "86%",
      maxWidth: 420,
      gap: space.lg,
      padding: space.xxl,
      backgroundColor: colors.background.secondary,
      borderRadius: corner.sheet,
    },
    actions: { flexDirection: "row", justifyContent: "flex-end", gap: space.xxl },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
