import { useState } from "react";
import { KeyboardAvoidingView, ScrollView, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { account } from "./client";
import { Icon } from "./icon";
import { ios, palettes, space, type, usePalette, useScheme, type Palette } from "./theme";
import { Button, Field, Prose } from "./ui";

/** The first screen: the name this device signs in as. */
export function SignInScreen() {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const [name, setName] = useState("");
  const submit = () => account.signIn(name);
  return (
    <KeyboardAvoidingView behavior={ios ? "padding" : undefined} style={styles.screen}>
      <ScrollView
        contentContainerStyle={[
          styles.content,
          { paddingTop: insets.top + space.xxxl, paddingBottom: insets.bottom + space.xxl },
        ]}
        keyboardShouldPersistTaps="handled"
      >
        <View style={styles.mark}>
          <Icon color={colors.content.onAccent} name="page" size={28} />
        </View>
        <Text accessibilityRole="header" style={styles.title}>
          Notes
        </Text>
        <Prose center>
          A workspace that lives on this device and syncs with everyone you share it with, online or
          not.
        </Prose>
        <View style={styles.form}>
          <Field
            accessibilityLabel="Your name"
            autoCapitalize="words"
            autoComplete="name"
            autoCorrect={false}
            onChangeText={setName}
            onSubmitEditing={submit}
            placeholder="Your name"
            returnKeyType="go"
            textContentType="name"
            value={name}
          />
          <Button disabled={name.trim() === ""} label="Continue" onPress={submit} />
        </View>
        <Text style={styles.footnote}>
          This demo signs your name on the device: it is who you say you are, not an account.
        </Text>
      </ScrollView>
    </KeyboardAvoidingView>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    screen: { flex: 1, backgroundColor: colors.background.primary },
    content: {
      flexGrow: 1,
      justifyContent: "center",
      alignItems: "center",
      gap: space.lg,
      paddingHorizontal: space.xxl,
    },
    mark: {
      width: 56,
      height: 56,
      alignItems: "center",
      justifyContent: "center",
      borderRadius: 16,
      borderCurve: "continuous",
      backgroundColor: colors.accent.base,
    },
    title: {
      fontFamily: type.family,
      fontSize: type.size.display,
      fontWeight: "700",
      letterSpacing: type.size.display * type.tracking.display,
      color: colors.content.primary,
    },
    form: {
      alignSelf: "stretch",
      maxWidth: 400,
      width: "100%",
      gap: space.md,
      marginTop: space.lg,
    },
    footnote: {
      maxWidth: 320,
      fontFamily: type.family,
      fontSize: type.size.footnote,
      lineHeight: type.size.footnote * type.leading.body,
      color: colors.content.tertiary,
      textAlign: "center",
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
