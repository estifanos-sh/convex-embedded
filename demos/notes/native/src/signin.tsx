import { useContext, useEffect, useState } from "react";
import { KeyboardAvoidingView, Linking, ScrollView, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { Shelf } from "./bodies";
import { account, drill } from "./client";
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
  const bodies = useContext(Shelf);
  useEffect(() => {
    drill.launch(bodies);
    const subscription = Linking.addEventListener("url", ({ url }) => drill.follow(url, bodies));
    return () => subscription.remove();
  }, [bodies]);
  return (
    <KeyboardAvoidingView behavior={ios ? "padding" : undefined} style={styles.screen}>
      <ScrollView
        contentContainerStyle={[
          styles.content,
          { paddingTop: insets.top + space.xxxl, paddingBottom: insets.bottom + space.xxl },
        ]}
        keyboardShouldPersistTaps="handled"
      >
        <Icon color={colors.accent.base} name="page" size={48} />
        <Text accessibilityRole="header" style={styles.title}>
          Notes
        </Text>
        <Prose center>Your pages, on every device, online or not.</Prose>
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
          Use the same name on another device to add it to your account.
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
