pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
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
