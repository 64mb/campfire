package chat.campfire

import androidx.test.platform.app.InstrumentationRegistry
import java.io.Closeable
import java.net.InetAddress
import java.security.KeyStore
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference
import javax.net.ssl.KeyManagerFactory
import javax.net.ssl.SSLContext
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.json.JSONArray
import org.json.JSONObject

private fun MockWebServer.useLoopbackTls() {
    val password = "campfire".toCharArray()
    val store = KeyStore.getInstance("PKCS12")
    InstrumentationRegistry.getInstrumentation().context.assets.open("loopback.p12").use {
        store.load(it, password)
    }
    val factory = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm())
    factory.init(store, password)
    val context = SSLContext.getInstance("TLS")
    context.init(factory.keyManagers, null, null)
    useHttps(context.socketFactory, false)
}

internal fun MockWebServer.startLoopback(tls: Boolean = true): String {
    if (tls) useLoopbackTls()
    start(InetAddress.getByName("127.0.0.1"), 0)
    val scheme = if (tls) "https" else "http"
    return "$scheme://127.0.0.1:$port"
}

internal class TestCampfireServer(tls: Boolean = false) : Closeable {
    private val server = MockWebServer()
    val signIns = LinkedBlockingQueue<JSONObject>()
    val olderRequests = LinkedBlockingQueue<RecordedRequest>()
    @Volatile var olderResponseGate: CountDownLatch? = null
    val submissions = LinkedBlockingQueue<RecordedRequest>()
    val downloadedFiles = LinkedBlockingQueue<RecordedRequest>()
    var signOutDelayMillis = 0L
    val signOuts = LinkedBlockingQueue<RecordedRequest>()
    val subscriptions = LinkedBlockingQueue<Subscription>()
    val confirmSubscriptions = AtomicBoolean(true)
    val failNextMessage = AtomicBoolean()
    @Volatile var messageResponseGate: CountDownLatch? = null
    private val posted = AtomicReference<JSONObject?>()
    private val token = AtomicReference<String?>()
    private val projectUpdate = AtomicBoolean()
    val origin: String
    val sessionCookie: String get() = "session=${checkNotNull(token.get())}"

    init {
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse = handle(request)
        }
        origin = server.startLoopback(tls)
    }

    private fun handle(request: RecordedRequest): MockResponse {
        if (request.getHeader("Origin") != origin || request.getHeader("Sec-Fetch-Site") != "same-origin") {
            return MockResponse().setResponseCode(403)
        }
        if (request.path == "/api/v1/session" && request.method == "POST") {
            val credentials = JSONObject(request.body.readUtf8())
            signIns.add(credentials)
            if (credentials.optString("email_address") != "reader@example.test" || credentials.optString("password") != "password") {
                return MockResponse().setResponseCode(401)
            }
            token.set(UUID.randomUUID().toString())
            return json(JSONObject()).addHeader("Set-Cookie", "$sessionCookie; Path=/; HttpOnly")
        }
        val activeToken = token.get()
        val authenticated = activeToken != null && request.getHeader("Cookie") == "session=$activeToken"
        if (request.path == "/api/v1/session" && request.method == "DELETE") {
            signOuts.add(request)
            if (!authenticated) return MockResponse().setResponseCode(401)
            token.compareAndSet(activeToken, null)
            return MockResponse().setResponseCode(204)
                .addHeader("Set-Cookie", "session=; Path=/; Max-Age=0")
                .setHeadersDelay(signOutDelayMillis, java.util.concurrent.TimeUnit.MILLISECONDS)
        }
        if (!authenticated) return MockResponse().setResponseCode(401)
        return when (request.path) {
            "/api/v1/me" -> json(JSONObject().put("user", author(1, "Reader")))
            "/api/v1/rooms" -> json(JSONObject().put("rooms", JSONArray()
                .put(JSONObject().put("id", 1).put("name", "General"))
                .put(JSONObject().put("id", 2).put("name", "Projects"))))
            "/api/v1/rooms/1/messages" -> when (request.method) {
                "POST" -> {
                    val response = if (failNextMessage.getAndSet(false)) MockResponse().setResponseCode(500)
                    else acceptMessage(request)
                    submissions.add(request)
                    messageResponseGate?.await(10, TimeUnit.SECONDS)
                    response
                }
                else -> page(10, listOf(message(10, "Latest from General"), message(11, "agenda.txt", attachment = "agenda.txt")) +
                    listOfNotNull(posted.get()))
            }
            "/api/v1/rooms/1/messages?before=10" -> {
                olderRequests.add(request)
                olderResponseGate?.await(20, TimeUnit.SECONDS)
                page(null, listOf(message(9, "Older from General")))
            }
            "/api/v1/rooms/2/messages" -> page(null, listOf(message(20, "Latest from Projects")) +
                listOfNotNull(message(21, "New project update").takeIf { projectUpdate.get() }))
            "/files/agenda.txt" -> MockResponse().setResponseCode(302).addHeader("Location", "/downloads/agenda.txt")
            "/downloads/agenda.txt" -> {
                downloadedFiles.add(request)
                MockResponse().addHeader("Content-Type", "text/plain").setBody("Agenda contents")
            }
            "/files/cross-origin" -> MockResponse().setResponseCode(302)
                .addHeader("Location", "//localhost:${server.port}/downloads/agenda.txt")
            "/cable" -> MockResponse().addHeader("Sec-WebSocket-Protocol", "actioncable-v1-json")
                .withWebSocketUpgrade(object : WebSocketListener() {
                    override fun onMessage(webSocket: WebSocket, text: String) {
                        val frame = JSONObject(text)
                        val identifier = JSONObject(frame.getString("identifier"))
                        if (confirmSubscriptions.get()) {
                            webSocket.send(JSONObject().put("type", "confirm_subscription")
                                .put("identifier", identifier.toString()).toString())
                        }
                        subscriptions.add(Subscription(request, frame.getString("command"), identifier, webSocket))
                    }
                })
            else -> MockResponse().setResponseCode(404)
        }
    }

    fun expireSession() { token.set(null) }

    private fun acceptMessage(request: RecordedRequest): MockResponse {
        val body = request.body.clone().readUtf8()
        val contentType = request.getHeader("Content-Type").orEmpty()
        val saved = when {
            contentType.startsWith("application/json") -> message(12, JSONObject(body).getString("body"), own = true)
            contentType.startsWith("multipart/form-data;") -> {
                val filename = Regex("""name="attachment"; filename="([^"]+)"""").find(body)?.groupValues?.get(1)
                    ?: return MockResponse().setResponseCode(422)
                message(12, filename, own = true, attachment = filename)
            }
            else -> return MockResponse().setResponseCode(415)
        }
        posted.set(saved)
        return json(saved, 201)
    }

    private fun page(before: Int?, messages: List<JSONObject>): MockResponse =
        json(JSONObject().put("before", before ?: JSONObject.NULL).put("messages", JSONArray(messages)))

    private fun author(id: Int, name: String) = JSONObject().put("id", id).put("name", name)

    private fun message(id: Int, text: String, own: Boolean = false, attachment: String? = null): JSONObject =
        JSONObject().put("id", id)
            .put("creator", if (own) author(1, "Reader") else author(2, "Writer"))
            .put("body", JSONObject().put("plain_text", text))
            .put("created_at", "2026-04-15T12:00:${id.toString().padStart(2, '0')}Z")
            .apply {
                if (attachment != null) put("attachment", JSONObject()
                    .put("filename", attachment)
                    .put("content_type", "text/plain")
                    .put("url", "/files/$attachment"))
            }

    private fun json(body: JSONObject, status: Int = 200): MockResponse =
        MockResponse().setResponseCode(status).addHeader("Content-Type", "application/json").setBody(body.toString())

    fun publishProjectMessage(socket: WebSocket) {
        projectUpdate.set(true)
        check(socket.send("""{"message":{"type":"messages_changed","room_id":2}}"""))
    }

    override fun close() = server.shutdown()

    data class Subscription(
        val request: RecordedRequest,
        val command: String,
        val identifier: JSONObject,
        val socket: WebSocket
    )
}

internal fun <T> LinkedBlockingQueue<T>.awaitItem(): T =
    checkNotNull(poll(10, TimeUnit.SECONDS)) { "Timed out waiting for a fixture request" }
