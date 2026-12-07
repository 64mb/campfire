# the native library looks up the prefixed Java classes and methods by name
-keep class livekit.org.webrtc.** { *; }
# webrtc initializes the shared jni bridge by its binary class and method names
-keep class livekit.org.jni_zero.JniZero {
    private static java.lang.Object[] init();
}
