# Android notifications

## Decision

The initial native client synchronizes messages while the app is open and catches up when it
reconnects. It does not promise notifications while the app is closed or suspended. The existing
server's VAPID Web Push delivery serves browser subscriptions, not native Android device tokens.

Use Firebase Cloud Messaging for a later native push implementation on devices with Google Play
services. It must include server-side registration and revocation of device tokens, an FCM HTTP v1
sender and Android notification permission and conversation notification handling. Firebase
credentials belong to the server deployment, never the APK. Prefer opaque wake-up hints and fetch
authorized content through the authenticated API rather than sending message text to the provider.

An incoming push is a hint to synchronize, not the source of truth for message ordering or delivery.
Deduplicate hints and handle token rotation, logout, expired sessions and removed room membership.
High priority is only appropriate for user-visible notifications. No Android push transport can
promise delivery after the user force-stops the app.

For devices without Google services, evaluate UnifiedPush as an optional transport after choosing
a distributor and testing device power management. Do not add a permanently running foreground
service merely to keep the current chat socket alive. This choice would require an ongoing system
notification and has a different battery and user experience cost.

## Size policy

Keep the first APK free of Firebase dependencies. Measure the optimized release APK before and
after adding push support, and report APK size separately from installed size and Play download
size. R8 and resource shrinking must remain enabled. The earlier 5 MB estimate is not a verified
limit or acceptance criterion.

## References

- [Android Doze and App Standby](https://developer.android.com/training/monitoring-device-state/doze-standby)
- [FCM Android message priority](https://firebase.google.com/docs/cloud-messaging/android-message-priority)
- [FCM HTTP v1 authorization](https://firebase.google.com/docs/cloud-messaging/auth-server)
- [Android notification permission](https://developer.android.com/develop/ui/views/notifications/notification-permission)
- [UnifiedPush](https://unifiedpush.org/)
