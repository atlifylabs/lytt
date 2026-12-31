pluginManagement {
    repositories {
        google()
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

rootProject.name = "lytt"
include(":app")

val localAtlifyAndroid = file("../../../android")
if (localAtlifyAndroid.exists()) {
    includeBuild(localAtlifyAndroid)
}
