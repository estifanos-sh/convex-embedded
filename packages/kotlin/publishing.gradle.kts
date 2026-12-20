import org.gradle.api.publish.PublishingExtension
import org.gradle.api.publish.maven.MavenPublication
import org.gradle.api.publish.maven.tasks.PublishToMavenRepository
import org.gradle.plugins.signing.SigningExtension

// docs/spec/runtime/kotlin.yaml, Published
val sourceDirectory = requireNotNull(buildscript.sourceFile).parentFile
val npmVersion = Regex("\"version\"\\s*:\\s*\"([^\"]+)\"")
    .find(File(sourceDirectory, "../embedded/package.json").readText())
    ?.groupValues?.get(1)
    ?: error("packages/embedded/package.json names no version")

group = "sh.estifanos.convex.embedded"
version = npmVersion

val notices = layout.projectDirectory.file("src/main/resources/META-INF/THIRD_PARTY_NOTICES")
val requireNotices = tasks.register("requireNotices") {
    doFirst {
        check(notices.asFile.exists()) { "run node tools/build.ts publish: ${notices.asFile} is absent" }
    }
}

extensions.configure<PublishingExtension> {
    publications.withType<MavenPublication>().configureEach {
        pom {
            name.set("Convex Embedded: ${project.name}")
            description.set(project.description ?: "Convex Embedded for Android")
            url.set("https://github.com/estifanos-sh/convex-embedded")
            licenses {
                license {
                    name.set("Apache License, Version 2.0")
                    url.set("https://www.apache.org/licenses/LICENSE-2.0.txt")
                    distribution.set("repo")
                }
            }
            organization {
                name.set("Estifanos, LLC")
                url.set("https://github.com/estifanos-sh")
            }
            developers {
                developer {
                    id.set("estifanos-sh")
                    name.set("Estifanos, LLC")
                    organization.set("Estifanos, LLC")
                    organizationUrl.set("https://github.com/estifanos-sh")
                }
            }
            scm {
                connection.set("scm:git:https://github.com/estifanos-sh/convex-embedded.git")
                developerConnection.set("scm:git:ssh://git@github.com/estifanos-sh/convex-embedded.git")
                url.set("https://github.com/estifanos-sh/convex-embedded")
            }
            issueManagement {
                system.set("GitHub")
                url.set("https://github.com/estifanos-sh/convex-embedded/issues")
            }
        }
    }
    repositories {
        maven {
            name = "local"
            url = uri(layout.buildDirectory.dir("repo"))
        }
        providers.gradleProperty("convexEmbeddedMaven").orNull?.let { remote ->
            maven {
                name = "remote"
                url = uri(remote)
                credentials {
                    username = providers.gradleProperty("convexEmbeddedMavenUser").orNull
                    password = providers.gradleProperty("convexEmbeddedMavenPassword").orNull
                }
            }
        }
    }
}

tasks.withType<PublishToMavenRepository>().configureEach { dependsOn(requireNotices) }

val signingKey = providers.gradleProperty("signingInMemoryKey")
afterEvaluate {
    if (signingKey.isPresent) {
        extensions.configure<SigningExtension> {
            useInMemoryPgpKeys(
                providers.gradleProperty("signingInMemoryKeyId").orNull,
                signingKey.get(),
                providers.gradleProperty("signingInMemoryKeyPassword").orNull,
            )
            sign(extensions.getByType<PublishingExtension>().publications)
        }
    }
}
