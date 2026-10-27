// A precompiled script plugin in an included build, the shape Android's own recipes give build
// logic that registers a generated source with the Android Gradle plugin's variant API
// (android/gradle-recipes, `addGeneratedSourceFolder`): a script applied with `apply(from)` has no
// classpath holding that API.
plugins {
    `kotlin-dsl`
}

dependencies {
    compileOnly("com.android.tools.build:gradle-api:9.4.1")
}
