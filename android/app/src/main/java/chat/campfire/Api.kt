package chat.campfire

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import okhttp3.*
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONObject
import java.security.KeyStore
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.asExecutor
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class SessionStore(context: Context) {
    private val prefs = context.getSharedPreferences("session", Context.MODE_PRIVATE)
    private fun key(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        return (store.getKey("campfire.session", null) as? SecretKey) ?: KeyGenerator.getInstance("AES", "AndroidKeyStore").apply {
            init(KeyGenParameterSpec.Builder("campfire.session", KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build())
        }.generateKey()
    }
    fun save(origin: String, cookies: List<Cookie>) {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, key()) }
        val payload = JSONObject().put("origin", origin).put("cookies", org.json.JSONArray(cookies.map { it.toString() })).toString()
        prefs.edit().putString("data", Base64.encodeToString(cipher.iv + cipher.doFinal(payload.toByteArray()), Base64.NO_WRAP)).apply()
    }
    fun load(): Pair<String, List<Cookie>>? = runCatching {
        val data = Base64.decode(prefs.getString("data", null) ?: return null, Base64.NO_WRAP)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, data.copyOfRange(0, 12))) }
        val json = JSONObject(String(cipher.doFinal(data.copyOfRange(12, data.size))))
        val origin = json.getString("origin")
        origin to (0 until json.getJSONArray("cookies").length()).mapNotNull { Cookie.parse(origin.toHttpUrl(), json.getJSONArray("cookies").getString(it)) }
    }.getOrNull()
    fun clear() { prefs.edit().clear().apply() }
}

class Api(
    val origin: String,
    private val store: SessionStore,
    initialCookies: List<Cookie> = emptyList(),
    private val persistCookies: Boolean = true,
) {
    private val base = origin.toHttpUrl()
    private var cookies = initialCookies
    private var active = true
    internal val isActive: Boolean get() = synchronized(this) { active }
    internal val avatarCache = AvatarCache()
    internal val imagePreviewCache = ImagePreviewCache()
    internal val imagePreviewLimiter = kotlinx.coroutines.sync.Semaphore(1)
    @Synchronized fun deactivate() {
        if (!active) return
        active = false
        cookies = emptyList()
        avatarCache.clear()
        imagePreviewCache.clear()
        // closing an idle TLS socket can write [close_notify] even after the last request finished
        Dispatchers.IO.asExecutor().execute {
            client.dispatcher.cancelAll()
            client.connectionPool.evictAll()
        }
    }
    @Synchronized fun clearSession() { deactivate(); store.clear() }
    @Synchronized internal fun beginSignOut(): Api {
        val revocation = Api(origin, store, cookies, persistCookies = false)
        clearSession()
        return revocation
    }

    private fun sameOrigin(url: HttpUrl) = url.scheme == base.scheme && url.host == base.host && url.port == base.port
    private val client = OkHttpClient.Builder().pingInterval(25, java.util.concurrent.TimeUnit.SECONDS).followRedirects(false).followSslRedirects(false).cookieJar(object : CookieJar {
        override fun loadForRequest(url: HttpUrl): List<Cookie> = synchronized(this@Api) { if (active && sameOrigin(url)) cookies.filter { it.expiresAt > System.currentTimeMillis() && it.matches(url) } else emptyList() }
        override fun saveFromResponse(url: HttpUrl, cookies: List<Cookie>) { if (sameOrigin(url)) synchronized(this@Api) {
            if (!active) return
            this@Api.cookies = (this@Api.cookies.filter { old -> cookies.none { it.name == old.name } } + cookies).filter { it.expiresAt > System.currentTimeMillis() }
            if (persistCookies) store.save(origin, this@Api.cookies)
        } }
    }).build()
    fun request(
        path: String,
        body: RequestBody? = null,
        method: String = if (body == null) "GET" else "POST",
        callTimeoutMillis: Long = 0,
    ): String {
        val url = base.resolve(path) ?: throw ApiFailure(R.string.error_url)
        if (!sameOrigin(url)) throw ApiFailure(R.string.error_origin)
        val call = client.newCall(builder(url).method(method, body).build())
        if (callTimeoutMillis > 0) call.timeout().timeout(callTimeoutMillis, java.util.concurrent.TimeUnit.MILLISECONDS)
        return call.execute().use { response ->
            val text = response.body?.string().orEmpty()
            if (!response.isSuccessful) throw responseFailure(response.code, method, url.encodedPath)
            text
        }
    }
    fun json(path: String, json: JSONObject) = request(path, json.toString().toRequestBody("application/json".toMediaType()))
    fun download(path: String, file: java.io.File) {
        val url = base.resolve(path) ?: throw ApiFailure(R.string.error_url)
        if (!sameOrigin(url)) throw ApiFailure(R.string.error_origin)
        var current = url
        repeat(6) {
            if (!sameOrigin(current)) throw ApiFailure(R.string.error_origin)
            var redirect: HttpUrl? = null
            client.newCall(builder(current).build()).execute().use { response ->
                if (response.code in listOf(301, 302, 303, 307, 308)) {
                    redirect = current.resolve(response.header("Location") ?: throw ApiFailure(R.string.error_redirect)) ?: throw ApiFailure(R.string.error_redirect)
                } else {
                    if (!response.isSuccessful) throw ApiFailure(R.string.error_download)
                    response.body!!.byteStream().use { input -> file.outputStream().use { input.copyTo(it) } }
                    return
                }
            }
            current = redirect!!
        }
        throw ApiFailure(R.string.error_redirect_limit)
    }

    private suspend fun <T> get(url: HttpUrl, read: (Response) -> T): T = suspendCancellableCoroutine { continuation ->
        val call = client.newCall(builder(url).build())
        continuation.invokeOnCancellation { call.cancel() }
        call.enqueue(object : Callback {
            override fun onFailure(call: Call, e: java.io.IOException) { continuation.resumeWithException(e) }
            override fun onResponse(call: Call, response: Response) {
                val result = try {
                    response.use(read)
                } catch (e: Exception) {
                    continuation.resumeWithException(e)
                    return
                }
                continuation.resume(result)
            }
        })
    }

    internal suspend fun messagePage(room: Long, before: Long? = null): JSONObject {
        val query = before?.let { "?before=$it" }.orEmpty()
        val url = checkNotNull(base.resolve("/api/v1/rooms/$room/messages$query"))
        return get(url) { response ->
            if (!response.isSuccessful) throw responseFailure(response.code, "GET", url.encodedPath)
            JSONObject(response.body?.string().orEmpty())
        }
    }

    suspend fun avatarBytes(path: String): ByteArray = imageBytes(path, 2 * 1024 * 1024)

    internal suspend fun imageBytes(path: String, maxBytes: Int): ByteArray {
        require(maxBytes in 1..20 * 1024 * 1024)
        var url = base.resolve(path) ?: throw ApiFailure(R.string.error_url)
        repeat(6) {
            if (!sameOrigin(url)) throw ApiFailure(R.string.error_origin)
            val result = get<Pair<HttpUrl?, ByteArray?>>(url) {
                if (it.code in listOf(301, 302, 303, 307, 308)) {
                    (url.resolve(it.header("Location") ?: throw ApiFailure(R.string.error_redirect)) ?: throw ApiFailure(R.string.error_redirect)) to null
                } else {
                    if (!it.isSuccessful) throw ApiFailure(R.string.error_download)
                    val body = it.body ?: throw ApiFailure(R.string.error_download)
                    if (body.contentLength() > maxBytes) throw ApiFailure(R.string.error_avatar_size)
                    val output = java.io.ByteArrayOutputStream()
                    body.byteStream().use { input ->
                        val buffer = ByteArray(8192)
                        while (true) {
                            val count = input.read(buffer)
                            if (count < 0) break
                            if (output.size() + count > maxBytes) throw ApiFailure(R.string.error_avatar_size)
                            output.write(buffer, 0, count)
                        }
                    }
                    null to output.toByteArray()
                }
            }
            result.second?.let { return it }
            url = result.first!!
        }
        throw ApiFailure(R.string.error_redirect_limit)
    }

    private fun builder(url: HttpUrl): Request.Builder {
        synchronized(this) { if (!active) throw ApiFailure(R.string.error_session) }
        return Request.Builder().url(url).header("Origin", origin).header("Sec-Fetch-Site", "same-origin")
    }
    fun socket(room: Long, changed: (Long?) -> Unit, disconnected: () -> Unit): WebSocket =
        subscribe(listOf(room), { id, message -> if (id == room) changed(message) }, disconnected)

    internal fun socketRooms(rooms: List<Long>, changed: (Long) -> Unit, disconnected: () -> Unit): WebSocket =
        subscribe(rooms, { room, _ -> changed(room) }, disconnected)

    private fun subscribe(rooms: List<Long>, changed: (Long, Long?) -> Unit, disconnected: () -> Unit): WebSocket {
        return client.newWebSocket(builder(base.resolve("/cable")!!).header("Sec-WebSocket-Protocol", "actioncable-v1-json").build(), object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                rooms.forEach { room ->
                    val identifier = JSONObject().put("channel", "MobileRoomChannel").put("room_id", room).toString()
                    webSocket.send(JSONObject().put("command", "subscribe").put("identifier", identifier).toString())
                }
            }
            override fun onMessage(webSocket: WebSocket, text: String) {
                val json = runCatching { JSONObject(text) }.getOrNull() ?: return
                if (json.optString("type") in listOf("reject_subscription", "disconnect")) { webSocket.cancel(); disconnected(); return }
                val message = json.optJSONObject("message")
                if (message?.optString("type") == "messages_changed") {
                    changed(message.optLong("room_id"), message.optLong("message_id").takeIf { it > 0 })
                }
                if (json.optString("type") == "confirm_subscription") {
                    runCatching { JSONObject(json.getString("identifier")).getLong("room_id") }.getOrNull()?.let { changed(it, null) }
                }
            }
            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) = disconnected()
            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                // [onClosed] requires both endpoints to send a close frame
                webSocket.close(1000, null)
            }
            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) = disconnected()
        })
    }

    companion object {
        fun normalize(value: String): String {
            val url = value.trim().toHttpUrl()
            val localTests = BuildConfig.DEBUG || BuildConfig.BUILD_TYPE == "integration"
            require((url.scheme == "https" || (localTests && url.scheme == "http" && url.host in listOf("127.0.0.1", "localhost"))) && url.username.isEmpty() && url.password.isEmpty() && url.encodedPath == "/" && url.query == null && url.fragment == null) { "Enter an HTTPS server origin, for example https://chat.example.com" }
            return url.toString().removeSuffix("/")
        }
    }
}
