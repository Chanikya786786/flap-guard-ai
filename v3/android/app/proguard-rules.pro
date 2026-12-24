# FlapGuard v3 Android R8 Full-Mode Keep Rules
# Preserve JNA native dispatch and UniFFI 0.33.0 generated Rust FFI bindings looked up via reflection.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class com.flapguard.v3.core.** { *; }

# JNA desktop JAR/AAR references optional java.awt classes not present on Android runtime
-dontwarn java.awt.**
-dontwarn javax.swing.**
