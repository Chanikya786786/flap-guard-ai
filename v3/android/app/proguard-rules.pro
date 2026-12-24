# FlapGuard v3 Android R8 Full-Mode Keep Rules
# Preserve JNA native dispatch and UniFFI 0.33.0 generated Rust FFI bindings
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class com.flapguard.v3.core.** { *; }

# Preserve ONNX Runtime Android JNI classes and native callbacks
-keep class ai.onnxruntime.** { *; }
-dontwarn ai.onnxruntime.**

# Preserve Google Tink AEAD & shaded protobuf classes
-keep class com.google.crypto.tink.proto.** { *; }
-keepclassmembers class * extends com.google.crypto.tink.shaded.protobuf.GeneratedMessageLite { *; }
-dontwarn com.google.crypto.tink.**

# Suppress optional desktop/build-time annotation warnings on Android
-dontwarn java.awt.**
-dontwarn javax.swing.**
-dontwarn org.codehaus.mojo.animal_sniffer.**
