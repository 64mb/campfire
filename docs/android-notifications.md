# Android notifications

## Current decision

The app can synchronize while visible or run an explicitly enabled foreground service without
Google services. Background reception is opt-in from the room list and uses an ongoing connection
notification with a stop action. Incoming messages use a separate notification channel and require
Android notification permission. Signing out stops reception. No boot receiver starts the service.

The foreground service uses Android's `specialUse` type with a manifest explanation for persistent,
user-enabled self-hosted chat reception. `dataSync` has a six-hour background limit on Android 15,
and `remoteMessaging` describes continuity between devices rather than ordinary server chat.

The service synchronizes authorized room history after room invalidations and reconnects. Message
IDs suppress duplicates and historical notifications, and the user's own messages are excluded.
Each update posts only the latest eligible message per room instead of flooding notifications.
Recovery inspects at most eight history pages (320 messages); older missed messages, including
ones beyond timestamp pagination boundaries, may not produce individual notifications. Chat
history remains available when opening the room.
The currently visible room does not produce system notifications. The first enabled synchronization
establishes a baseline instead of notifying about existing history. The service does not implement
server-side room mute preferences.

This mode is not a delivery guarantee. Doze can suspend network access even with a foreground
service, and vendor battery settings can stop work. Force-stop prevents reception; after the service
is killed, reopening the visible app resumes the saved opt-in. Missed history is synchronized when connectivity
returns. Background reception consumes more battery than provider-based push.

## Future push transports

The server's VAPID Web Push subscriptions serve browsers, not native Android device tokens.
Firebase Cloud Messaging remains an optional later transport for devices with Google Play services.
It requires server-side device registration/revocation, an FCM HTTP v1 sender and token rotation.
Credentials belong to server deployment, never the APK. Prefer opaque wake-up hints and fetch
content through the authenticated API. An incoming push is a synchronization hint, not the source
of truth for ordering or delivery. No transport guarantees reception after force-stop.

For devices without Google services, UnifiedPush can be evaluated after choosing a distributor and
testing device power management. Neither provider is required by the foreground-service mode.

## Size policy

Keep Firebase dependencies out of the current APK. Measure the optimized release APK after changes,
separately from installed size and Play download size. R8 and resource shrinking remain enabled.

## References

- [Android foreground service types](https://developer.android.com/develop/background-work/services/fgs/service-types#special-use)
- [Foreground service background-start restrictions](https://developer.android.com/develop/background-work/services/fgs/restrictions-bg-start)
- [Android Doze and App Standby](https://developer.android.com/training/monitoring-device-state/doze-standby)
- [Android notification permission](https://developer.android.com/develop/ui/compose/notifications/notification-permission)
- [FCM Android message priority](https://firebase.google.com/docs/cloud-messaging/android-message-priority)
- [FCM HTTP v1 authorization](https://firebase.google.com/docs/cloud-messaging/auth-server)
- [UnifiedPush](https://unifiedpush.org/)
