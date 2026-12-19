import java.util.Properties
plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// Versão canônica (gost#87, lacraia#104): o VERSION da raiz é a fonte
// única — sem override por propriedade Gradle ou variável de ambiente,
// sem valor padrão silencioso. Spec: docs/versao-canonica-apk.md;
// conferência executável: scripts/check-apk-version.sh.
val canonicalVersion: String = run {
    val versionFile = rootProject.file("../../VERSION")
    val line = if (versionFile.exists()) {
        versionFile.readText().lines().firstOrNull { it.isNotBlank() }?.trim()
    } else {
        null
    }
    if (line.isNullOrEmpty()) {
        throw GradleException("ERR_VERSION_FILE_MISSING: VERSION ausente ou vazio em ${versionFile.path} (ver docs/versao-canonica-apk.md)")
    }
    line
}

val canonicalVersionCode: Int = run {
    val devMatch = Regex("""-dev\.(\d+)""").find(canonicalVersion)
    if (devMatch != null) {
        return@run devMatch.groupValues[1].toInt()
    }
    val semverMatch = Regex("""^(\d+)\.(\d+)\.(\d+)$""").find(canonicalVersion)
    if (semverMatch != null) {
        val (major, minor, patch) = semverMatch.destructured
        return@run major.toInt() * 10000 + minor.toInt() * 100 + patch.toInt()
    }
    throw GradleException("ERR_VERSION_CODE_UNDEFINED: VERSION '$canonicalVersion' sem contador -dev.<N> nem forma X.Y.Z (ver docs/versao-canonica-apk.md)")
}

android {
    namespace = "in.twolp.lacraia.app"
    compileSdk = 34

    defaultConfig {
        applicationId = "in.twolp.lacraia.app"
        minSdk = 26
        targetSdk = 34
        versionCode = canonicalVersionCode
        versionName = canonicalVersion

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    signingConfigs {
        create("release") {
            val userHome = System.getProperty("user.home")
            val keystoreProps = file("$userHome/.android/in_twolp_release.properties")
            val releaseKeystore = file("$userHome/.android/in_twolp_release.keystore")
            val debugKeystore = file("$userHome/.android/debug.keystore")

            if (keystoreProps.exists() && releaseKeystore.exists()) {
                val props = Properties().apply {
                    keystoreProps.inputStream().use { load(it) }
                }
                storeFile = releaseKeystore
                storePassword = props.getProperty("storePassword")
                keyAlias = props.getProperty("keyAlias", "in_twolp")
                keyPassword = props.getProperty("keyPassword")
            } else if (debugKeystore.exists()) {
                storeFile = debugKeystore
                storePassword = "android"
                keyAlias = "androiddebugkey"
                keyPassword = "android"
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.getByName("release")
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }
    buildFeatures {
        viewBinding = true
    }

    sourceSets {
        getByName("main") {
            assets.srcDirs(
                rootProject.file("../../site/app"),
                rootProject.file("../../site/assets")
            )
            // Core Rust embarcado (lacraia-jni, ticket #91): a .so é
            // gerada por scripts/build-native-android.sh antes do Gradle
            // (na CI, passo dedicado do job deploy-apk).
            jniLibs.srcDirs("src/main/jniLibs")
        }
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("com.google.android.material:material:1.12.0")
    implementation("androidx.webkit:webkit:1.11.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.8.1")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    implementation("org.json:json:20240303")
    testImplementation("junit:junit:4.13.2")
}
