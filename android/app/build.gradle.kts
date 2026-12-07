plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}
val releaseVersion = providers.environmentVariable("CAMPFIRE_ANDROID_VERSION").orElse("1.0.0").get()
val versionMatch = Regex("(0|[1-9][0-9]{0,3})[.](0|[1-9][0-9]{0,2})[.](0|[1-9][0-9]{0,2})").matchEntire(releaseVersion)
    ?: error("CAMPFIRE_ANDROID_VERSION must be major.minor.patch")
val (major, minor, patch) = versionMatch.destructured
val releaseVersionCode = major.toLong() * 1_000_000 + minor.toInt() * 1_000 + patch.toInt()
require(releaseVersionCode in 1..2_100_000_000) { "Android version code is out of range" }

android {
    namespace = "chat.campfire"
    compileSdk = 35
    defaultConfig {
        applicationId = "chat.campfire"
        minSdk = 35
        targetSdk = 35
        versionCode = releaseVersionCode.toInt()
        versionName = releaseVersion
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }
    buildFeatures { compose = true; buildConfig = true }
    packaging {
        jniLibs.useLegacyPackaging = true
    }
    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "voice-proguard-rules.pro")
        }
        create("integration") {
            initWith(getByName("debug"))
            applicationIdSuffix = ".integration"
            if (providers.environmentVariable("CAMPFIRE_TEST_MINIFIED").orNull == "1") {
                testProguardFiles("integration-test-proguard-rules.pro")
                isDebuggable = false
                isMinifyEnabled = true
                isShrinkResources = true
                proguardFiles(
                    getDefaultProguardFile("proguard-android-optimize.txt"),
                    "voice-proguard-rules.pro",
                    "integration-proguard-rules.pro",
                )
            }
            matchingFallbacks += "debug"
        }
    }
    testBuildType = "integration"
    sourceSets.getByName("integration") {
        manifest.srcFile("src/debug/AndroidManifest.xml")
        res.srcDir("src/debug/res")
    }
    compileOptions { sourceCompatibility = JavaVersion.VERSION_17; targetCompatibility = JavaVersion.VERSION_17 }
    kotlinOptions { jvmTarget = "17" }
}
dependencies {
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation(platform("androidx.compose:compose-bom:2025.06.01"))
    androidTestImplementation("androidx.compose.ui:ui-test-junit4")
    androidTestImplementation("androidx.test:runner:1.6.2")
    androidTestImplementation("androidx.test:rules:1.6.1")
    androidTestImplementation("androidx.test.espresso:espresso-intents:3.6.1")
    androidTestImplementation("com.squareup.okhttp3:mockwebserver:4.12.0")
    implementation(platform("androidx.compose:compose-bom:2025.06.01"))
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.9.1")
    implementation("androidx.activity:activity-compose:1.10.1")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.core:core-ktx:1.16.0")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    implementation("io.github.webrtc-sdk:android-prefixed-stripped:150.7871.09")
}
