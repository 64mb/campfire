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
    private fun preferences(context: Context) = context.getSharedPreferences("background_mode", Context.MODE_PRIVATE)

    fun initialize(context: Context) { enabled.value = preferences(context).getBoolean("enabled", false) }

    @Synchronized fun enable(context: Context) {
        if (!context.getSystemService(NotificationManager::class.java).areNotificationsEnabled()) throw ApiFailure(R.string.error_notifications_permission)
        preferences(context).edit().putBoolean("enabled", true).apply()
        enabled.value = true
        try { ContextCompat.startForegroundService(context, Intent(context, BackgroundMessagingService::class.java)) }
        catch (error: Exception) { disable(context); throw ApiFailure(R.string.error_background_start) }
    }

    @Synchronized fun disable(context: Context) {
        preferences(context).edit().putBoolean("enabled", false).apply()
        enabled.value = false
        serviceApi?.deactivate()
        serviceApi = null
        context.getSystemService(NotificationManager::class.java).cancelAll()
        context.stopService(Intent(context, BackgroundMessagingService::class.java))
    }

    @Synchronized fun register(context: Context, api: Api): Boolean {
        if (!preferences(context).getBoolean("enabled", false)) { api.deactivate(); return false }
        serviceApi?.deactivate()
        serviceApi = api
        return true
    }

    @Synchronized fun notify(context: Context, api: Api?, tag: String?, id: Int, notification: Notification) {
        if (enabled.value && serviceApi === api && api != null) context.getSystemService(NotificationManager::class.java).notify(tag, id, notification)
    }

    @Synchronized fun unregister(api: Api?) {
        api?.deactivate()
        if (serviceApi === api) serviceApi = null
    }
}

internal fun shouldNotifyMessage(id: Long, cursor: Long?, authorId: Long, userId: Long, roomId: Long, visibleRoom: Long?): Boolean =
    cursor != null && id > cursor && authorId != userId && roomId != visibleRoom
