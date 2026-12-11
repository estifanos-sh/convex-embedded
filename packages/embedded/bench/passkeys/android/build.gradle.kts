// The bench's passkey provider for Android emulators (`packages/embedded/bench/p2p/passkey.ts`).
// Never shipped: `tools/build.ts` refuses a shipped tree that names it.
plugins {
    id("com.android.application") version "9.4.1"
}

android {
    namespace = "dev.convex.embedded.passkeys"
    compileSdk = 37

    defaultConfig {
        applicationId = "dev.convex.embedded.passkeys"
        // A credential provider service is Android 14's.
        minSdk = 34
        targetSdk = 37
        versionCode = 1
        versionName = "1.0"
    }
}

dependencies {
    implementation("androidx.credentials:credentials:1.6.0")
}
