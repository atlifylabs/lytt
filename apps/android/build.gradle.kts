// Kotlin 2.2 metadata requires R8 8.10.21. Keep the existing Gradle
// baseline shared with the Android libraries and override only the shrinker.
// https://developer.android.com/build/kotlin-support
buildscript {
    repositories { google(); mavenCentral() }
    dependencies { classpath("com.android.tools:r8:8.10.21") }
}

plugins {
    alias(libs.plugins.android.application) apply false
    alias(libs.plugins.kotlin.android) apply false
    alias(libs.plugins.kotlin.compose) apply false
}
