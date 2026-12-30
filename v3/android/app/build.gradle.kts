plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "com.flapguard.v3"
    compileSdk = 37

    defaultConfig {
        applicationId = "com.flapguard.v3"
        minSdk = 26
        targetSdk = 36
        versionCode = 8
        versionName = "3.0.0-rc.5"

    }

    // Emit dedicated 64-bit ABI-split APKs (~half download size on ARM64 clinical devices)
    splits {
        abi {
            isEnable = true
            reset()
            include("arm64-v8a", "x86_64")
            isUniversalApk = false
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
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
    }

    packaging {
        jniLibs {
            // Store .so files uncompressed and 16 KB zip-aligned for direct mmap on Android 15-17+
            useLegacyPackaging = false
        }
    }

    testOptions {
        unitTests.all { test ->
            // Point JNA directly at compiled Rust flapguard-mobile native library for zero-mock FFI tests
            test.systemProperty(
                "jna.library.path",
                rootProject.file("../target/release").absolutePath,
            )
        }
    }
}

dependencies {
    val composeBom = platform("androidx.compose:compose-bom:2026.08.00")
    implementation(composeBom)

    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-graphics")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.compose.material3:material3")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")

    // CameraX 1.6.1 with native Adobe DNG RAW + real-time YUV420 rPPG frame analysis
    val cameraXVersion = "1.6.1"
    implementation("androidx.camera:camera-core:$cameraXVersion")
    implementation("androidx.camera:camera-camera2:$cameraXVersion")
    implementation("androidx.camera:camera-lifecycle:$cameraXVersion")
    implementation("androidx.camera:camera-video:$cameraXVersion")
    implementation("androidx.camera:camera-view:$cameraXVersion")

    // Modern encrypted offline outbox: Jetpack DataStore 1.3.0 + Google Tink 1.24.0 (AES-256-GCM + Android Keystore)
    implementation("androidx.datastore:datastore:1.3.0")
    implementation("com.google.crypto.tink:tink-android:1.24.0")

    // Authenticated TLS 1.3 HTTP sync client
    implementation("com.squareup.okhttp3:okhttp:5.5.1")

    // On-device ONNX Runtime Android 1.31.1 (16 KB ELF page-size compliant)
    implementation("com.microsoft.onnxruntime:onnxruntime-android:1.31.1")

    // JNA 5.19.1: 16 KB-aligned Android AAR for APK + desktop JVM JAR for real Rust UniFFI unit tests
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    testImplementation("net.java.dev.jna:jna:5.19.1")
    testImplementation("junit:junit:4.13.2")
}

dependencyLocking {
    lockMode = LockMode.STRICT
}

val lockedAndroidAppConfigs = setOf(
    "debugCompileClasspath",
    "debugRuntimeClasspath",
    "releaseCompileClasspath",
    "releaseRuntimeClasspath",
    "debugUnitTestCompileClasspath",
    "debugUnitTestRuntimeClasspath",
)

configurations.configureEach {
    if (name in lockedAndroidAppConfigs) {
        resolutionStrategy.activateDependencyLocking()
    }
}
