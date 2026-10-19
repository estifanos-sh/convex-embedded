plugins {
    id("com.android.library") version "9.4.1"
    id("org.jetbrains.kotlin.plugin.serialization") version "2.4.21"
}

val libraryVersion = "0.0.0"

android {
    namespace = "dev.convex.android"
    compileSdk = 37

    defaultConfig {
        minSdk = 26
        buildConfigField("String", "LIBRARY_VERSION", "\"$libraryVersion\"")
        consumerProguardFiles("consumer-rules.pro")
    }

    buildFeatures {
        buildConfig = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    sourceSets {
        getByName("main") {
            // `node scripts/build.ts mobile android` writes `libconvex_embedded_mobile.so` per ABI.
            jniLibs.directories.add("../embedded/native/android")
            // `node scripts/build.ts icu` writes the ICU data file the core maps in place from the APK.
            assets.directories.add("../embedded/dist/icu")
        }
    }

    androidResources {
        noCompress += "dat"
    }

    packaging {
        jniLibs {
            useLegacyPackaging = false
        }
    }
}

dependencies {
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.11.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    implementation("com.squareup.okhttp3:okhttp:5.5.0")
}
