package chat.campfire

import android.app.*
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import android.os.SystemClock
import android.net.Uri
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.channels.Channel
import okhttp3.WebSocket
import org.json.JSONObject
import java.security.MessageDigest

internal class BackgroundMessagingService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var worker: Worker? = null
    private val manager get() = getSystemService(NotificationManager::class.java)
    private val cursors by lazy { getSharedPreferences("message_cursors", MODE_PRIVATE) }
    private data class WatchedRoom(val id: Long, val name: String)
    private class Worker(val generation: Long) {
        var job: Job? = null
        @Volatile var api: Api? = null
    }

    override fun onCreate() {
        super.onCreate()
        manager.createNotificationChannel(NotificationChannel(SERVICE_CHANNEL, getString(R.string.background_channel), NotificationManager.IMPORTANCE_LOW))
        manager.createNotificationChannel(NotificationChannel(MESSAGE_CHANNEL, getString(R.string.messages_channel), NotificationManager.IMPORTANCE_DEFAULT))
        startForeground(SERVICE_ID, ongoing(false), ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val generation = BackgroundMode.foregroundStarted()
        if (intent?.action == STOP) { BackgroundMode.disable(this); return START_NOT_STICKY }
        if (generation == null) { stopSelf(startId); return START_NOT_STICKY }
        val running = worker
        if (running?.generation != generation || running.job?.isActive != true) {
            running?.job?.cancel()
            val next = Worker(generation)
            worker = next
            next.job = scope.launch { receiveMessages(next, startId) }
        }
        return START_NOT_STICKY
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        scope.cancel()
        BackgroundMode.unregister(worker?.api)
        stopForeground(STOP_FOREGROUND_REMOVE)
        super.onDestroy()
    }

    private fun activityIntent(roomId: Long? = null): PendingIntent {
        val intent = Intent(this, MainActivity::class.java).setData(Uri.parse("campfire://messages/${roomId ?: "rooms"}")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        if (roomId != null) intent.putExtra(ROOM_ID, roomId)
        return PendingIntent.getActivity(this, roomId?.hashCode() ?: 0, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

    private fun ongoing(connected: Boolean): Notification = Notification.Builder(this, SERVICE_CHANNEL)
        .setSmallIcon(R.drawable.ic_notification).setContentTitle(getString(R.string.background_title))
        .setContentText(getString(if (connected) R.string.background_connected else R.string.background_connecting))
        .setContentIntent(activityIntent()).setOngoing(true).setOnlyAlertOnce(true)
        .addAction(android.R.drawable.ic_menu_close_clear_cancel, getString(R.string.background_stop), PendingIntent.getService(this, 0, Intent(this, BackgroundMessagingService::class.java).setAction(STOP), PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE))
        .setCategory(Notification.CATEGORY_SERVICE).build()

    private fun updateOngoing(client: Api, connected: Boolean) {
        if (BackgroundMode.enabled.value) BackgroundMode.notify(this, client, null, SERVICE_ID, ongoing(connected))
    }

    private suspend fun receiveMessages(worker: Worker, startId: Int) {
        try {
            val store = SessionStore(this)
            val saved = store.load()
            currentCoroutineContext().ensureActive()
            if (saved == null) { BackgroundMode.disableFromWorker(this, worker.generation, null); return }
            val client = Api(saved.first, store, saved.second)
            worker.api = client
            currentCoroutineContext().ensureActive()
            if (!BackgroundMode.register(worker.generation, client)) return
            var userId: Long? = null
            while (userId == null && currentCoroutineContext().isActive && BackgroundMode.enabled.value) {
                try { userId = JSONObject(client.request("/api/v1/me")).getJSONObject("user").getLong("id") }
                catch (error: Exception) {
                    if (error is CancellationException) throw error
                    if (error is ApiFailure && error.resource in setOf(R.string.error_session, R.string.error_notifications_permission)) { BackgroundMode.disableFromWorker(this, worker.generation, client); return }
                    updateOngoing(client, false)
                    delay(3000)
                }
            }
            val currentUserId = userId ?: return
            val account = MessageDigest.getInstance("SHA-256").digest("${client.origin}\n$currentUserId".toByteArray()).joinToString("") { "%02x".format(it) }
            while (currentCoroutineContext().isActive && BackgroundMode.enabled.value) {
                var socket: WebSocket? = null
                val events = Channel<Long>(64, BufferOverflow.DROP_OLDEST)
                try {
                    var rooms = rooms(client)
                    rooms.forEach { synchronize(client, account, currentUserId, it) }
                    socket = client.socketRooms(rooms.map { it.id }, { events.trySend(it) }, { events.trySend(-1) })
                    var refreshAt = SystemClock.elapsedRealtime() + 60_000
                    while (currentCoroutineContext().isActive && BackgroundMode.enabled.value) {
                        val event = withTimeoutOrNull((refreshAt - SystemClock.elapsedRealtime()).coerceAtLeast(0)) { events.receive() }
                        if (event == -1L) break
                        if (event == null) {
                            val updated = rooms(client)
                            if (updated.map { it.id }.toSet() != rooms.map { it.id }.toSet()) break
                            rooms = updated
                            refreshAt = SystemClock.elapsedRealtime() + 60_000
                            rooms.forEach { synchronize(client, account, currentUserId, it) }
                        } else {
                            val pending = mutableSetOf(event)
                            repeat(63) { events.tryReceive().getOrNull()?.let { pending.add(it) } }
                            if (-1L in pending) break
                            rooms.filter { it.id in pending }.forEach { synchronize(client, account, currentUserId, it) }
                            updateOngoing(client, true)
                        }
                    }
                } catch (error: Exception) {
                    if (error is CancellationException) throw error
                    if (error is ApiFailure && error.resource in setOf(R.string.error_session, R.string.error_notifications_permission)) { BackgroundMode.disableFromWorker(this, worker.generation, client); return }
                } finally { socket?.cancel(); events.close(); updateOngoing(client, false) }
                delay(3000)
            }
        } catch (error: Exception) {
            if (error is CancellationException) throw error
            BackgroundMode.disableFromWorker(this, worker.generation, worker.api)
        } finally { BackgroundMode.unregister(worker.api); stopSelf(startId) }
    }

    private fun rooms(client: Api): List<WatchedRoom> {
        if (!manager.areNotificationsEnabled()) throw ApiFailure(R.string.error_notifications_permission)
        val array = JSONObject(client.request("/api/v1/rooms")).getJSONArray("rooms")
        return (0 until array.length()).map { array.getJSONObject(it).let { room -> WatchedRoom(room.getLong("id"), room.getString("name")) } }
    }

    private fun synchronize(client: Api, account: String, userId: Long, room: WatchedRoom) {
        val key = "$account.${room.id}"
        val cursor = if (cursors.contains(key)) cursors.getLong(key, 0) else null
        var page = JSONObject(client.request("/api/v1/rooms/${room.id}/messages"))
        val collected = mutableListOf<JSONObject>()
        for (pageIndex in 0 until 8) {
            val array = page.getJSONArray("messages")
            for (index in 0 until array.length()) collected.add(array.getJSONObject(index))
            val oldest = collected.minOfOrNull { it.getLong("id") }
            if (cursor == null || oldest == null || oldest <= cursor || page.isNull("before") || pageIndex == 7) break
            val before = page.getLong("before")
            page = try { JSONObject(client.request("/api/v1/rooms/${room.id}/messages?before=$before")) }
                catch (error: ApiFailure) { if (error.status == 404) break else throw error }
        }
        val latest = collected.maxOfOrNull { it.getLong("id") } ?: cursor ?: 0
        val notification = cursor?.let {
            val message = collected.distinctBy { it.getLong("id") }.filter {
                shouldNotifyMessage(it.getLong("id"), cursor, it.getJSONObject("creator").getLong("id"), userId, room.id, BackgroundMode.visibleRoom)
            }.maxByOrNull { it.getLong("id") }
            message?.let {
                val author = message.getJSONObject("creator")
                val body = message.getJSONObject("body").optString("plain_text").ifBlank { message.optJSONObject("attachment")?.optString("filename") ?: getString(R.string.new_message) }
                Notification.Builder(this, MESSAGE_CHANNEL).setSmallIcon(R.drawable.ic_notification)
                    .setContentTitle(getString(R.string.message_notification_title, room.name, author.getString("name")))
                    .setContentText(body.take(240)).setStyle(Notification.BigTextStyle().bigText(body.take(1000)))
                    .setContentIntent(activityIntent(room.id)).setAutoCancel(true).setCategory(Notification.CATEGORY_MESSAGE)
                    .setVisibility(Notification.VISIBILITY_PRIVATE).setGroup("campfire.messages")
                    .setPublicVersion(Notification.Builder(this, MESSAGE_CHANNEL).setSmallIcon(R.drawable.ic_notification).setContentTitle(getString(R.string.app_name)).setContentText(getString(R.string.new_message)).build()).build()
            }
        }
        BackgroundMode.ifCurrent(client) {
            if (notification != null) manager.notify(key, room.id.hashCode(), notification)
            cursors.edit().putLong(key, maxOf(latest, cursor ?: 0)).apply()
        }
    }

    companion object {
        const val ROOM_ID = "notification_room_id"
        private const val STOP = "chat.campfire.STOP_BACKGROUND"
        private const val SERVICE_ID = 1001
        private const val SERVICE_CHANNEL = "background_connection"
        private const val MESSAGE_CHANNEL = "chat_messages"
    }
}
