plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "com.rustmesh.vpn"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.rustmesh.vpn"
        minSdk = 26
        targetSdk = 35
        versionCode = 2
        versionName = "0.2.0"
        // Les .so Rust sont dans src/main/jniLibs (cargo ndk -o ...)
        ndk { abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64") }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.15.0")
    // Scanner de QR code de Google Play Services : aucune permission caméra requise.
    implementation("com.google.android.gms:play-services-code-scanner:16.1.0")
}
