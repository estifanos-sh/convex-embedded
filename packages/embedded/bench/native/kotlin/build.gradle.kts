plugins {
    id("com.android.application") version "9.4.1"
    id("org.jetbrains.kotlin.plugin.serialization") version "2.4.21"
    id("sh.estifanos.convex.embedded")
}

// The host comparison's Kotlin side (`packages/embedded/bench/native/diagnose.ts android --hosts`):
// a Release build over the bench's application, as the React Native diagnostics build bundles it.
android {
    namespace = "dev.convex.embedded.bench"
    compileSdk = 37

    defaultConfig {
        applicationId = "dev.convex.embedded.bench"
        minSdk = 26
        targetSdk = 37
        versionCode = 1
        versionName = "1.0"
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

convexEmbedded {
    val linear = layout.projectDirectory.dir("../../linear").asFile.canonicalPath
    convex.set("$linear/convex")
    local.set(listOf("$linear/local"))
    providers.gradleProperty("signingKeyFile").orNull?.let { signingKeyFile.set(file(it)) }
}

dependencies {
    implementation("sh.estifanos.convex.embedded:android:0.0.19")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.12.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    implementation("androidx.activity:activity-ktx:1.13.0")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.11.0")
}
