import org.gradle.api.publish.PublishingExtension
import org.gradle.api.publish.maven.MavenPublication

plugins {
    id("com.android.library") version "9.5.3"
    id("org.jetbrains.kotlin.plugin.serialization") version "2.4.21"
    `maven-publish`
    signing
}

description = "Convex Embedded for Android: the Convex Android client's API over the device's own store"

android {
    namespace = "sh.estifanos.convex.embedded"
    compileSdk = 37

    publishing {
        singleVariant("release") {
            withSourcesJar()
            withJavadocJar()
        }
    }

    defaultConfig {
        minSdk = 31
        consumerProguardFiles("consumer-rules.pro")
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    sourceSets {
        getByName("main") {
            // docs/spec/runtime/kotlin.yaml, Packed
            jniLibs.directories.add("../platforms/react-native/native/android")
        }
    }

    testOptions {
        unitTests.all { it.testLogging.showStandardStreams = true }
    }

    packaging {
        jniLibs {
            useLegacyPackaging = false
        }
        resources {
            excludes -= setOf("/META-INF/LICENSE", "/META-INF/NOTICE")
        }
    }
}

dependencies {
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.11.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    implementation("com.squareup.okhttp3:okhttp:5.5.0")
    implementation("com.google.android.gms:play-services-auth-blockstore:16.4.0")
    implementation("androidx.lifecycle:lifecycle-process:2.11.1")
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
}

// docs/spec/runtime/kotlin.yaml, Published
afterEvaluate {
    extensions.configure<PublishingExtension> {
        publications.register<MavenPublication>("release") {
            from(components["release"])
            artifactId = "android"
        }
    }
}

apply(from = "publishing.gradle.kts")
