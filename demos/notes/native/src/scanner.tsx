import { CameraView, useCameraPermissions } from "expo-camera";
import * as Haptics from "expo-haptics";
import { useRef } from "react";
import { Modal, Pressable, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { Icon } from "./icon";
import { ios, palettes, radius, space, type, usePalette, useScheme, type Palette } from "./theme";
import { Button, Prose } from "./ui";

/**
 * The camera, reading one QR code: the first text it reads is handed to `onScanned` once, and the
 * scanner closes. Typing the text instead is the same call, for when no camera can read it.
 */
export function Scanner({
  title,
  hint,
  onScanned,
  onClose,
}: {
  title: string;
  hint: string;
  onScanned: (text: string) => void;
  onClose: () => void;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const [permission, request] = useCameraPermissions();
  const read = useRef(false);
  return (
    <Modal
      animationType="slide"
      onRequestClose={onClose}
      presentationStyle={ios ? "fullScreen" : undefined}
      visible
    >
      <View style={styles.screen}>
        {permission?.granted === true ? (
          <CameraView
            barcodeScannerSettings={{ barcodeTypes: ["qr"] }}
            facing="back"
            onBarcodeScanned={({ data }) => {
              if (read.current) return;
              read.current = true;
              void Haptics.notificationAsync(Haptics.NotificationFeedbackType.Success);
              onScanned(data);
            }}
            style={StyleSheet.absoluteFill}
          />
        ) : (
          <View style={styles.ask}>
            <Icon color={colors.content.tertiary} name="scanCode" size={32} />
            <Prose center>
              {permission?.canAskAgain === false
                ? "Camera access is off for Notes. Turn it on in Settings to scan a code."
                : "Notes uses the camera to read the code on your other device."}
            </Prose>
            {permission?.canAskAgain === false ? null : (
              <Button label="Allow camera" onPress={() => void request()} />
            )}
          </View>
        )}
        <View style={[styles.top, { paddingTop: insets.top + space.sm }]}>
          <Pressable accessibilityRole="button" hitSlop={12} onPress={onClose}>
            <Text style={styles.cancel}>Cancel</Text>
          </Pressable>
        </View>
        <View style={styles.frame} pointerEvents="none" />
        <View style={[styles.caption, { paddingBottom: insets.bottom + space.xxl }]}>
          <Text style={styles.title}>{title}</Text>
          <Text style={styles.hint}>{hint}</Text>
        </View>
      </View>
    </Modal>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    screen: { flex: 1, backgroundColor: "#000000" },
    ask: {
      flex: 1,
      alignItems: "center",
      justifyContent: "center",
      gap: space.lg,
      padding: space.xxl,
      backgroundColor: colors.background.primary,
    },
    top: {
      position: "absolute",
      top: 0,
      left: space.lg,
    },
    cancel: {
      fontFamily: type.family,
      fontSize: type.size.headline,
      fontWeight: "500",
      color: "#ffffff",
    },
    frame: {
      position: "absolute",
      alignSelf: "center",
      top: "30%",
      width: 240,
      height: 240,
      borderWidth: 2,
      borderColor: "#ffffffcc",
      borderRadius: radius.large,
      borderCurve: "continuous",
    },
    caption: {
      position: "absolute",
      left: 0,
      right: 0,
      bottom: 0,
      paddingHorizontal: space.xxl,
      gap: space.xs,
      alignItems: "center",
    },
    title: {
      fontFamily: type.family,
      fontSize: type.size.headline,
      fontWeight: "600",
      color: "#ffffff",
      textAlign: "center",
    },
    hint: {
      fontFamily: type.family,
      fontSize: type.size.footnote,
      color: "#ffffffcc",
      textAlign: "center",
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
