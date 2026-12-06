package chat.campfire

import android.app.NotificationManager
import android.app.Notification
import android.content.Context
import android.content.Intent
import androidx.core.content.ContextCompat
import kotlinx.coroutines.flow.MutableStateFlow

internal object BackgroundMode {
    val enabled = MutableStateFlow(false)
    @Volatile var visibleRoom: Long? = null
    private var serviceApi: Api? = null
    private var foregroundStartPending = false
    private var generation = 0L
    private fun preferences(context: Context) = context.getSharedPreferences("background_mode", Context.MODE_PRIVATE)

    @Synchronized fun initialize(context: Context) { enabled.value = preferences(context).getBoolean("enabled", false) }

    @Synchronized fun enable(context: Context) {
        if (!context.getSystemService(NotificationManager::class.java).areNotificationsEnabled()) throw ApiFailure(R.string.error_notifications_permission)
        preferences(context).edit().putBoolean("enabled", true).apply()
        if (!enabled.value) generation++
        enabled.value = true
        if (foregroundStartPending || serviceApi != null) return
        foregroundStartPending = true
        try {
            checkNotNull(ContextCompat.startForegroundService(context, Intent(context, BackgroundMessagingService::class.java)))
        } catch (_: Exception) {
            foregroundStartPending = false
            disable(context)
            throw ApiFailure(R.string.error_background_start)
        }
    }

    @Synchronized fun foregroundStarted(): Long? {
        foregroundStartPending = false
        return generation.takeIf { enabled.value }
    }

    @Synchronized fun disable(context: Context) {
        preferences(context).edit().putBoolean("enabled", false).apply()
        enabled.value = false
        serviceApi?.deactivate()
        serviceApi = null
        context.getSystemService(NotificationManager::class.java).cancelAll()
        // stopping a pending foreground service can crash the process before [startForeground] runs
        if (!foregroundStartPending) context.stopService(Intent(context, BackgroundMessagingService::class.java))
    }

    @Synchronized fun disableFromWorker(context: Context, startedGeneration: Long, api: Api?) {
        if (enabled.value && startedGeneration == generation && serviceApi === api) disable(context)
    }

    @Synchronized fun register(startedGeneration: Long, api: Api): Boolean {
        if (!enabled.value || startedGeneration != generation || !api.isActive) return false
        serviceApi?.deactivate()
        serviceApi = api
        return true
    }

    @Synchronized fun notify(context: Context, api: Api?, tag: String?, id: Int, notification: Notification) {
        if (enabled.value && serviceApi === api && api != null) context.getSystemService(NotificationManager::class.java).notify(tag, id, notification)
    }

    @Synchronized fun ifCurrent(api: Api, action: () -> Unit) {
        if (enabled.value && serviceApi === api) action()
    }

    @Synchronized fun unregister(api: Api?) {
        api?.deactivate()
        if (serviceApi === api) serviceApi = null
    }
}

internal fun shouldNotifyMessage(id: Long, cursor: Long?, authorId: Long, userId: Long, roomId: Long, visibleRoom: Long?): Boolean =
    cursor != null && id > cursor && authorId != userId && roomId != visibleRoom
