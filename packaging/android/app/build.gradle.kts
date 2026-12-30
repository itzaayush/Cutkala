plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

fun env(name: String) = System.getenv(name)?.takeIf { it.isNotEmpty() }

android {
    namespace = "io.github.itzaayush.cutkala"
    compileSdk = 36

    defaultConfig {
        applicationId = "io.github.itzaayush.cutkala"
        minSdk = 33
        targetSdk = 35
        versionName = env("CUTKALA_VERSION") ?: "0.0.0"
        versionCode = (env("CUTKALA_BUILD") ?: "1").toInt()
    }
    // build.sh puts libcutkala.so here
    sourceSets["main"].jniLibs.srcDir("jniLibs")

    signingConfigs {
        env("CUTKALA_KEYSTORE")?.let { path ->
            create("release") {
                storeFile = file(path)
                storePassword = env("CUTKALA_KEYSTORE_PASSWORD")
                keyAlias = "cutkala"
                keyPassword = env("CUTKALA_KEYSTORE_PASSWORD")
            }
        }
    }
    buildTypes {
        release {
            isMinifyEnabled = false
            // without the key the .apk still installs, but not over one signed with it
            signingConfig = signingConfigs.findByName("release") ?: signingConfigs.getByName("debug")
        }
    }
    // The emulator build may open a port, for the automatic test. The other one has no network.
    flavorDimensions += "use"
    productFlavors {
        create("device") { dimension = "use" }
        create("emulator") {
            dimension = "use"
            applicationIdSuffix = ".emulator"
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    packaging { jniLibs { useLegacyPackaging = false } }
    lint { checkReleaseBuilds = false }
}

kotlin { compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) } }

dependencies {
    implementation("androidx.appcompat:appcompat:1.7.1")
    implementation("androidx.core:core-ktx:1.17.0")
    implementation("androidx.games:games-activity:4.4.0")
}