// Builds Friends' Android library as one AAR, engineering.casimir:shenzhen-friends (../tools/package.sh runs it), straight
// from the monorepo's sources: no copy, so what is published is exactly this checkout.
pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

@Suppress("UnstableApiUsage")
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "shenzhen-friends"
