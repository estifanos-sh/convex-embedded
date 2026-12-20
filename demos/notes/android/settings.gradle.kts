pluginManagement {
    includeBuild("../../../packages/kotlin/plugin")
    repositories {
        google {
            content {
                includeGroupByRegex("com\\.android.*")
                includeGroupByRegex("com\\.google.*")
                includeGroupByRegex("androidx.*")
            }
        }
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}

includeBuild("../../../packages/kotlin") {
    dependencySubstitution {
        substitute(module("sh.estifanos.convex.embedded:android")).using(project(":"))
    }
}

rootProject.name = "notes"
