pluginManagement {
    repositories {
        google()
        maven(url = "https://maven-central.storage-download.googleapis.com/maven2/")
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        maven(url = "https://maven-central.storage-download.googleapis.com/maven2/")
        mavenCentral()
        // Required by transitive dependency com.github.davidliu:audioswitch from io.livekit:livekit-android
        maven(url = "https://jitpack.io") {
            content {
                includeGroup("com.github.davidliu")
            }
        }
    }
}

rootProject.name = "AgentReactAndroid"
include(":app")
