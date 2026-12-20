// docs/spec/runtime/kotlin.yaml, Packed
plugins {
    `kotlin-dsl`
    `maven-publish`
    signing
}

description = "Convex Embedded's Gradle plugin: compiles an Android app's device functions into its pack"

java {
    withSourcesJar()
    withJavadocJar()
}

dependencies {
    compileOnly("com.android.tools.build:gradle-api:9.5.3")
}

apply(from = "../publishing.gradle.kts")
