plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "id.or.oo.pr"
    compileSdk = 37
    ndkVersion = "27.2.12479018"

    defaultConfig {
        applicationId = "id.or.oo.pr"
        minSdk = 28
        targetSdk = 35
        versionCode = providers.gradleProperty("prVersionCode").orNull?.toInt() ?: 1
        versionName = providers.gradleProperty("prVersionName").orNull ?: "1.0.0"

        ndk {
            abiFilters += listOf("arm64-v8a")
        }

        packaging {
            jniLibs {
                useLegacyPackaging = true
            }
        }
    }

    val releaseStoreFile = providers.gradleProperty("prReleaseStoreFile").orNull
    val releaseSigning = releaseStoreFile?.let {
        signingConfigs.create("release") {
            storeFile = file(it)
            storePassword = providers.gradleProperty("prReleaseStorePassword").get()
            keyAlias = providers.gradleProperty("prReleaseKeyAlias").get()
            keyPassword = providers.gradleProperty("prReleaseKeyPassword").get()
        }
    }

    buildTypes {
        release {
            signingConfig = releaseSigning
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))
        }
        debug {
            isDebuggable = true
        }
    }


    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("com.google.android.material:material:1.12.0")

    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.8.7")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.8.7")

    val composeBom = platform("androidx.compose:compose-bom:2026.09.00")
    implementation(composeBom)
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material:material-icons-extended")

    implementation(project(":proot-engine"))
    implementation(project(":termlib"))
    implementation(project(":session-core"))

    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.9.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")
    testImplementation("junit:junit:4.13.2")
    testImplementation(testFixtures(project(":session-core")))
}
