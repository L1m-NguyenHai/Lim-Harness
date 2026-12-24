plugins {
    id("com.android.application")
}

// CI passes -PappVersion=X.Y.Z from the release tag.
val appVersion = providers.gradleProperty("appVersion").getOrElse("0.1.0")
val versionParts = appVersion.split(".").map { it.toInt() }
require(versionParts.size == 3 && versionParts.all { it in 0..999 }) { "appVersion must be X.Y.Z" }

// The path of the release keystore; without it the APK gets the debug key (docs/releasing.md).
val keystorePath = System.getenv("OH_ANDROID_KEYSTORE").orEmpty()

android {
    namespace = "dev.lim.harness.mobile"
    compileSdk = 36

    defaultConfig {
        applicationId = "dev.lim.harness.mobile"
        minSdk = 26
        // 36 is what Google Play asks for since 31 August 2026. 37 also puts every address on the
        // company's own network behind a runtime permission (ACCESS_LOCAL_NETWORK), which this
        // app would then have to ask for.
        targetSdk = 36
        versionCode = versionParts[0] * 1_000_000 + versionParts[1] * 1_000 + versionParts[2]
        versionName = appVersion
    }

    signingConfigs {
        if (keystorePath.isNotEmpty()) {
            create("release") {
                storeFile = file(keystorePath)
                storePassword = System.getenv("OH_ANDROID_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("OH_ANDROID_KEY_ALIAS")
                // A PKCS12 keystore, keytool's default, has one password for the store and its key.
                keyPassword = storePassword
            }
        }
    }

    buildTypes {
        release {
            signingConfig = signingConfigs.getByName(if (keystorePath.isNotEmpty()) "release" else "debug")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    // No encrypted dependency list for Google inside the APK.
    dependenciesInfo {
        includeInApk = false
        includeInBundle = false
    }
}

dependencies {
    // FileProvider (camera photos) and window insets that work the same from Android 8 on.
    implementation("androidx.core:core:1.18.0")
    testImplementation("junit:junit:4.13.2")
}
