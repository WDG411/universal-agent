# Keep Kotlinx Serialization generated classes
-keepattributes *Annotation*, InnerClasses, Signature
-dontnote kotlinx.serialization.AnnotationsKt
-keepclassmembers class kotlinx.serialization.json.** {
    *** Companion;
}
-keepclasseswithmembers class kotlinx.serialization.json.** {
    kotlinx.serialization.KSerializer serializer(...);
}
-keep,includedescriptorclasses class com.agentreact.android.core.network.**$$serializer { *; }
-keepclassmembers class com.agentreact.android.core.network.** {
    *** Companion;
}
-keep,includedescriptorclasses class com.agentreact.android.core.update.**$$serializer { *; }
-keepclassmembers class com.agentreact.android.core.update.** {
    *** Companion;
}
-keep class com.agentreact.android.core.update.** { *; }

# Keep Sherpa-ONNX JNI native bridge classes and members
-keep class com.k2fsa.sherpa.onnx.** { *; }

# Suppress optional OkHttp / Okio platform warnings under R8
-dontwarn okhttp3.**
-dontwarn okio.**
