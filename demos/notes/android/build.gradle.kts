import java.net.URI
import java.util.Properties

plugins {
    id("com.android.application") version "9.5.3"
    id("org.jetbrains.kotlin.plugin.compose") version "2.4.21"
    id("org.jetbrains.kotlin.plugin.serialization") version "2.4.21"
    id("sh.estifanos.convex.embedded")
}

// The deployment the app replicates with: `-PdeploymentUrl=...`, else the repository's
// `.env.local`, as the Swift demo's build reads it; empty is a device with no deployment. Inside
// the emulator the host's loopback is 10.0.2.2, so a local backend needs no `adb reverse`.
val deploymentUrl = providers.gradleProperty("deploymentUrl").orElse(
    providers.fileContents(rootProject.layout.projectDirectory.file("../../../.env.local")).asText.map { text ->
        Properties().apply { load(text.reader()) }.getProperty("VITE_CONVEX_URL").orEmpty().trim('"')
    },
).orElse("").map { url ->
    Regex("^(https?://)(127\\.0\\.0\\.1|localhost)(?=[:/]|$)").replace(url) { it.groupValues[1] + "10.0.2.2" }
}

// The deployment's site, which serves the web demo and takes the demo's telemetry (`/telemetry`).
val siteUrl = deploymentUrl.map { url ->
    url.replace(Regex("\\.convex\\.cloud(?=/|$)"), ".convex.site").replace(Regex(":3210(?=/|$)"), ":3211")
}

// Where an invite link points: `-PlinkOrigin=...`, else the deployment's site, which serves the web
// demo (`demos/notes/convex/http.ts`), so a link opened where the app is not installed opens the
// web app's join screen. The app opens `<origin>/join` itself (an app link); with no origin, its
// filter names the reserved `invalid` host, which no link carries.
val linkOrigin = providers.gradleProperty("linkOrigin").orElse(siteUrl).map { it.trimEnd('/') }
val linkUri = linkOrigin.map { URI(it.ifEmpty { "https://invalid" }) }

android {
    namespace = "dev.convex.embedded.notes"
    compileSdk = 37

    defaultConfig {
        applicationId = "dev.convex.embedded.notes"
        minSdk = 26
        targetSdk = 37
        versionCode = 1
        versionName = "1.0"
        buildConfigField("String", "DEPLOYMENT_URL", "\"${deploymentUrl.get()}\"")
        buildConfigField("String", "LINK_ORIGIN", "\"${linkOrigin.get()}\"")
        buildConfigField("String", "SITE_URL", "\"${siteUrl.get().trimEnd('/')}\"")
        manifestPlaceholders["linkScheme"] = linkUri.get().scheme
        manifestPlaceholders["linkHost"] = linkUri.get().host
        providers.gradleProperty("applicationIdSuffix").orNull?.let { applicationIdSuffix = it }
    }

    // The release build is what the demo is judged by: Compose runs unoptimized in a debuggable
    // build. It signs with the debug key, so it installs on any emulator or device.
    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.getByName("debug")
        }
        // The p2p harness's and the latency benches' build: release's code and optimisation, plus
        // the drill and the `perf` log (`src/bench`), so what they measure is what ships. Release
        // and debug take the no-op `Drill` and `Perf` in `src/release`.
        create("bench") {
            initWith(getByName("release"))
            matchingFallbacks += listOf("release")
        }
    }

    sourceSets {
        getByName("debug").kotlin.srcDir("src/release/kotlin")
    }

    buildFeatures {
        buildConfig = true
        compose = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

// The schema seals a private space's content, so its device pack is signed: the key is a PEM file,
// `-PsigningKeyFile=...`, else the repository's `.env.local`'s `CONVEX_EMBEDDED_SIGNING_KEY_FILE`
// (an absolute path), which the web, Swift and React Native demos read too.
val signing = providers.gradleProperty("signingKeyFile").orElse(
    providers.fileContents(rootProject.layout.projectDirectory.file("../../../.env.local")).asText.map { text ->
        Properties().apply { load(text.reader()) }.getProperty("CONVEX_EMBEDDED_SIGNING_KEY_FILE").orEmpty().trim('"')
    },
).orNull

convexEmbedded {
    signing?.takeIf { it.isNotEmpty() }?.let { signingKeyFile.set(file(it)) }
}

dependencies {
    implementation("sh.estifanos.convex.embedded:android:0.0.19")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.12.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    implementation(platform("androidx.compose:compose-bom:2026.09.00"))
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.11.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.0")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.0")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    // Material 3 Expressive (its theme, flexible app bars, floating toolbar and segmented list
    // items) is internal or absent in 1.4.0, the BOM's material3; 1.5 is in beta.
    implementation("androidx.compose.material3:material3:1.5.0-beta02")
    implementation("androidx.compose.material3.adaptive:adaptive-layout:1.3.0")
    // The Google code scanner: Play services' own scan screen, so the app asks for no camera permission.
    implementation("com.google.android.gms:play-services-code-scanner:16.1.0")
    // ModuleInstallClient (18.2+): the scanner's module asked for and installed before a scan.
    implementation("com.google.android.gms:play-services-base:18.11.1")
    implementation("com.google.zxing:core:3.5.3")
    // The system's own prompt before this phone adds another: `rememberAuthenticationLauncher`.
    implementation("androidx.biometric:biometric-compose:1.4.0")
    // Passkeys: Credential Manager, and Google Password Manager as its provider below Android 14.
    implementation("androidx.credentials:credentials:1.6.0")
    implementation("androidx.credentials:credentials-play-services-auth:1.6.0")
}
