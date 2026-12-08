# the instrumentation runner calls into the target app's tracing library
-keep class androidx.tracing.Trace { *; }
# the instrumentation apk shares kotlin runtime classes with the target apk
-keep class kotlin.** { *; }
-keep class kotlinx.coroutines.** { *; }
# instrumentation calls these app entry points across the separately built apk boundary
-keep class chat.campfire.Api { *; }
-keep class chat.campfire.SessionStore { *; }
-keep class chat.campfire.Room { *; }
-keep class chat.campfire.VoiceCall { *; }
-keep class chat.campfire.VoiceOutput { *; }
-keep class chat.campfire.VoiceOutputState { *; }
-keep enum chat.campfire.VoiceOutputKind { *; }
-keep class chat.campfire.VoiceCallService { *; }
-keep class chat.campfire.VoiceCallService$Companion { *; }
-keep class chat.campfire.VoiceApiKt { *; }
-keep class chat.campfire.VoiceStatus { *; }
-keep class chat.campfire.VoiceJoin { *; }
-keep class chat.campfire.VoiceParticipant { *; }
-keep class chat.campfire.VoicePeer { *; }
-keep enum chat.campfire.VoicePeerState { *; }
-keep class chat.campfire.ApiFailure { *; }
