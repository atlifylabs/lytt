import java.util.Properties
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.android)
    alias(libs.plugins.kotlin.compose)
}

android {
    namespace = "com.atlify.lytt"
    compileSdk = 35
    buildToolsVersion = "34.0.0"
    ndkVersion = "27.1.12297006"

    defaultConfig {
        manifestPlaceholders["homePeer"] = "com.atlify.heim"
        applicationId = "com.atlify.lytt"
        minSdk = 31
        targetSdk = 31
        versionCode = providers.gradleProperty("versionCode").get().toInt()
        versionName = providers.gradleProperty("versionName").get()
        ndk {
            abiFilters += if (project.hasProperty("emulator")) listOf("arm64-v8a", "x86_64") else listOf("arm64-v8a")
        }
    }

    sourceSets {
        getByName("main") {
            java.srcDir("src/main/rust-gen")
        }
    }

    val keystoreProps = Properties().apply {
        rootProject.file("keystore.properties").takeIf { it.exists() }?.inputStream()?.use { load(it) }
    }
    signingConfigs {
        create("release") {
            if (!keystoreProps.isEmpty) {
                storeFile = rootProject.file(keystoreProps.getProperty("storeFile"))
                storePassword = keystoreProps.getProperty("storePassword")
                keyAlias = keystoreProps.getProperty("keyAlias")
                keyPassword = keystoreProps.getProperty("keyPassword")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
            if (!keystoreProps.isEmpty) {
                signingConfig = signingConfigs.getByName("release")
            } else if (project.hasProperty("strictReleaseSigning")) {
                error("strictReleaseSigning enabled but keystore.properties is missing")
            } else {
                signingConfig = signingConfigs.getByName("debug")
            }
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    lint { disable += "ExpiredTargetSdkVersion" }
}

kotlin { compilerOptions { jvmTarget = JvmTarget.JVM_17 } }

dependencies {
    implementation(libs.atlify.heim)
    implementation(libs.atlify.core)
    implementation(libs.atlify.runtime)
    implementation(libs.atlify.scanner)
    implementation(libs.atlify.eink.ui)
    implementation("com.google.zxing:core:3.5.3")
    implementation(libs.androidx.compose.material.icons.extended)
    implementation(libs.androidx.media)
    implementation(libs.kotlinx.coroutines.android)
    testImplementation(libs.junit)
}
