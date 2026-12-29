plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "com.torratdev.dust"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.torratdev.dust"
        minSdk = 28 // Blood android-arm64 cdylib requires API 28+
        targetSdk = 35
        versionCode = 1
        versionName = "0.1.0"
        ndk {
            abiFilters += "arm64-v8a"
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    sourceSets {
        getByName("main") {
            // Relative to platform/android/app -> experiments/blood-dust/packages/android_jni/kotlin
            java.srcDir("../../../packages/android_jni/kotlin")
            jniLibs.srcDir("src/main/jniLibs")
        }
    }
}
