# Android

The Android app requires Android 8 or later and a trusted HTTPS server certificate. It uses a user-started foreground service for its WebSocket connection. It has no Firebase dependency. A persistent notification shows status and lets the user stop the service.

Android can suspend or end the process because of Doze, manufacturer policy, user action, or resource pressure. The receiver reconnects with jittered backoff while it is running. If the user force-stops the app or Android ends the process, open CNox and start background delivery again. Battery exemptions remain under system settings and user control. The photo import feature needs no storage permission. Camera capture uses a separate camera app when the user requests it.

## Build

Use JDK 17, Gradle 8.10.2, Android SDK Platform 35, Build Tools 35.0.0 and NDK 27.2.12479018. Set `ANDROID_HOME`, install the two Rust Android targets, then run the build script.

```sh
rustup target add aarch64-linux-android x86_64-linux-android
./scripts/build-android.sh
adb install artifacts/android/app-debug.apk
```

The APKs contain ARM64 and x86-64 JNI libraries. The script produces the debug APK, release APK and release AAB. Without a signing configuration, release outputs are unsigned. For signed releases set `CNOX_ANDROID_KEYSTORE`, `CNOX_ANDROID_STORE_PASSWORD`, `CNOX_ANDROID_KEY_ALIAS` and `CNOX_ANDROID_KEY_PASSWORD` through local environment variables or private CI secrets. Keep keystores and passwords outside the repository.
