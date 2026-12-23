package chat.campfire

import android.content.Intent
import android.Manifest
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.Alignment
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import androidx.core.content.ContextCompat
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.*
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import okhttp3.MultipartBody
import okhttp3.RequestBody
import okhttp3.MediaType.Companion.toMediaTypeOrNull
import okio.BufferedSink
import org.json.JSONObject
import java.io.File
import java.util.UUID

class MainActivity : ComponentActivity() {
    private var notificationRoom by mutableStateOf<Long?>(null)
    private val uiApi = mutableStateOf<Api?>(null)
    private val ownedClients = mutableSetOf<Api>()
    private fun createClient(origin: String, store: SessionStore): Api = Api(origin, store).also { ownedClients.add(it) }
    private fun releaseClient(client: Api) { client.deactivate(); ownedClients.remove(client) }
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        BackgroundMode.initialize(this)
        val store = SessionStore(this)
        uiApi.value = store.load()?.let { Api(it.first, store, it.second).also { ownedClients.add(it) } }
        notificationRoom = intent.getLongExtra(BackgroundMessagingService.ROOM_ID, -1).takeIf { it >= 0 }
        setContent { MaterialTheme(colorScheme = if (isSystemInDarkTheme()) darkColorScheme() else lightColorScheme()) { Campfire(uiApi, ::createClient, ::releaseClient, notificationRoom) { notificationRoom = null; intent.removeExtra(BackgroundMessagingService.ROOM_ID) } } }
    }
    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        notificationRoom = intent.getLongExtra(BackgroundMessagingService.ROOM_ID, -1).takeIf { it >= 0 }
    }
    override fun onDestroy() {
        super.onDestroy()
        ownedClients.toList().forEach(Api::deactivate)
        ownedClients.clear()
    }
    override fun onResume() {
        super.onResume()
        if (BackgroundMode.enabled.value) runCatching { BackgroundMode.enable(this) }
    }
}

data class RoomAvatarData(val name: String, val url: String?)
data class Room(val id: Long, val name: String, val avatars: List<RoomAvatarData>)
private val failureSaver = listSaver<ApiFailure?, Int>(
    save = { failure -> failure?.let { listOfNotNull(it.resource, it.status) }.orEmpty() },
    restore = { saved -> saved.firstOrNull()?.let { ApiFailure(it, saved.getOrNull(1)) } }
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Campfire(clientState: MutableState<Api?>, createClient: (String, SessionStore) -> Api, releaseClient: (Api) -> Unit, requestedRoom: Long? = null, onRoomConsumed: () -> Unit = {}) {
    val context = LocalContext.current
    val store = remember { SessionStore(context) }
    var api by clientState
    var server by rememberSaveable { mutableStateOf("") }
    var email by rememberSaveable { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var currentUserId by remember { mutableStateOf<Long?>(null) }
    var rooms by remember { mutableStateOf(emptyList<Room>()) }
    var room by remember { mutableStateOf<Room?>(null) }
    var messages by remember { mutableStateOf(emptyList<Message>()) }
    var before by remember { mutableStateOf<Long?>(null) }
    var draftOwner by rememberSaveable { mutableStateOf<String?>(null) }
    var draft by rememberSaveable { mutableStateOf("") }
    var pendingId by rememberSaveable { mutableStateOf(UUID.randomUUID().toString()) }
    var pendingUri by remember { mutableStateOf<Uri?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by rememberSaveable(stateSaver = failureSaver) { mutableStateOf<ApiFailure?>(null) }
    var connected by remember { mutableStateOf(false) }
    var historyLoading by remember { mutableStateOf(false) }
    var roomsLoading by remember { mutableStateOf(api != null) }
    val scope = rememberCoroutineScope()
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val historyScope = key(api, room) { rememberCoroutineScope() }
    val historyMutex = remember(api, room) { Mutex() }
    var loadingOlder by remember(api, room) { mutableStateOf(false) }
    val messageListState = key(room?.id) { rememberLazyListState() }
    val backgroundEnabled by BackgroundMode.enabled.collectAsState()
    val compositionClient = api
    val notificationPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted && api != null) {
            try { BackgroundMode.enable(context) } catch (failure: Exception) { error = displayFailure(failure) }
        } else if (!granted) error = ApiFailure(R.string.error_notifications_permission)
    }
    DisposableEffect(lifecycle, api, room?.id) {
        fun updateVisibility() { BackgroundMode.visibleRoom = if (api != null && lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)) room?.id else null }
        val observer = LifecycleEventObserver { _, _ -> updateVisibility() }
        lifecycle.addObserver(observer)
        updateVisibility()
        onDispose { lifecycle.removeObserver(observer); BackgroundMode.visibleRoom = null }
    }
    fun openRoom(selected: Room) {
        if (room?.id == selected.id) return
        // [draft] and [pendingId] survive activity recreation while [room] is loaded again
        val owner = "${api?.origin}/${currentUserId}/${selected.id}"
        if (draftOwner != owner) {
            draft = ""
            pendingUri = null
            pendingId = UUID.randomUUID().toString()
        }
        draftOwner = owner
        error = null
        messages = emptyList()
        before = null
        historyLoading = true
        room = selected
    }
    LaunchedEffect(requestedRoom, rooms, roomsLoading) {
        if (requestedRoom != null && api != null && !roomsLoading) {
            rooms.firstOrNull { it.id == requestedRoom }?.let { openRoom(it) }
            onRoomConsumed()
        }
    }
    fun work(block: suspend () -> Unit) {
        if (busy) return
        val client = api
        val selected = room
        busy = true
        error = null
        scope.launch {
            try {
                block()
            } catch (e: Exception) {
                if (e is CancellationException) throw e
                if (api === client && room === selected) error = displayFailure(e)
            } finally {
                busy = false
            }
        }
    }
    suspend fun loadRooms(client: Api) {
        val result = withContext(Dispatchers.IO) {
            val user = JSONObject(client.request("/api/v1/me")).getJSONObject("user").getLong("id")
            user to JSONObject(client.request("/api/v1/rooms"))
        }
        val response = result.second
        if (api !== client) return
        currentUserId = result.first
        rooms = response.getJSONArray("rooms").let { rows -> (0 until rows.length()).map { rows.getJSONObject(it).let { row -> Room(row.getLong("id"), row.getString("name"), row.optJSONArray("avatars")?.let { avatars ->
            (0 until minOf(avatars.length(), 4)).map { index -> avatars.getJSONObject(index).let { avatar -> RoomAvatarData(avatar.optString("name", row.getString("name")), avatar.optString("avatar_url").takeIf { it.isNotBlank() && it != "null" }) } }
        }.orEmpty()) } } }
    }
    fun historyWork(selected: Room, block: suspend (Api) -> Unit) {
        val client = api ?: return
        historyScope.launch {
            if (api !== client || room !== selected) return@launch
            try {
                block(client)
            } catch (failure: Exception) {
                if (failure is CancellationException) throw failure
                if (api === client && room === selected) error = displayFailure(failure)
            }
        }
    }

    suspend fun refresh(client: Api, selected: Room, changedIds: Set<Long>? = null) = historyMutex.withLock {
        if (api !== client || room !== selected) return@withLock
        val history = MessageHistory(messages, before)
        val result = withContext(Dispatchers.IO) {
            history.refresh(changedIds) { cursor -> client.messagePage(selected.id, cursor) }
        }
        if (api === client && room === selected) {
            val followLatest = messageListState.firstVisibleItemIndex == 0 && messageListState.firstVisibleItemScrollOffset == 0
            val changed = messages != result.messages
            if (changed) messages = result.messages
            before = result.before
            if (changed && followLatest) messageListState.requestScrollToItem(0)
        }
    }

    LaunchedEffect(api) { currentUserId = null; api?.let { client -> roomsLoading = true; try { loadRooms(client) } catch (e: Exception) { if (e is CancellationException) throw e; error = displayFailure(e) } finally { roomsLoading = false } } }
    LaunchedEffect(compositionClient, room) {
        val client = compositionClient ?: return@LaunchedEffect
        val selected = room ?: return@LaunchedEffect
        messages = emptyList()
        before = null
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
        historyLoading = messages.isEmpty()
        try { refresh(client, selected) } catch (e: Exception) {
            if (e is CancellationException) throw e
            if (!client.isActive) return@repeatOnLifecycle
            error = displayFailure(e)
        } finally { historyLoading = false }
        while (isActive && client.isActive) {
            var socket: okhttp3.WebSocket? = null
            val events = HistoryEvents()
            try {
                currentCoroutineContext().ensureActive()
                if (!client.isActive) return@repeatOnLifecycle
                socket = client.socket(selected.id, events::changed, events::close)
                while (events.awaitChange()) {
                    connected = true
                    try {
                        refresh(client, selected, events.takeChanges())
                        error = null
                    } catch (e: Exception) {
                        if (e is CancellationException) throw e
                        if (!client.isActive) return@repeatOnLifecycle
                        error = displayFailure(e)
                        break
                    }
                }
            } catch (failure: Exception) {
                if (failure is CancellationException) throw failure
                if (!client.isActive) return@repeatOnLifecycle
                error = displayFailure(failure)
            } finally { connected = false; socket?.cancel(); events.close() }
            delay(3000)
        }
        }
    }
    BackHandler(room != null || busy) { if (!busy) { room = null; draft = ""; pendingUri = null; pendingId = UUID.randomUUID().toString() } }
    Scaffold(topBar = { TopAppBar(title = { Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) { if (room == null) Icon(painterResource(R.drawable.ic_campfire), contentDescription = null, tint = androidx.compose.ui.graphics.Color.Unspecified, modifier = Modifier.size(32.dp)); Column { Text(room?.name ?: stringResource(R.string.app_name), maxLines = 1, overflow = TextOverflow.Ellipsis); if (room != null) Text(if (connected) stringResource(R.string.connected) else stringResource(R.string.reconnecting), style = MaterialTheme.typography.labelSmall) } } }, navigationIcon = {
        if (room != null) TextButton(enabled = !busy, onClick = { room = null; draft = ""; pendingUri = null; pendingId = UUID.randomUUID().toString() }) { ActionLabel(R.drawable.ic_back, stringResource(R.string.back)) }
    }, actions = {
        if (room == null) {
            Row(Modifier.padding(end = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                LanguageMenu(enabled = !busy)
                val client = api
                MoreActionsMenu(enabled = !busy, onSignOut = client?.let {
                    {
                        VoiceCallService.stop(context)
                        VoiceCallService.dismissError()
                        BackgroundMode.disable(context)
                        val revocation = client.beginSignOut()
                        releaseClient(client)
                        draftOwner = null
                        currentUserId = null
                        api = null
                        room = null
                        rooms = emptyList()
                        messages = emptyList()
                        draft = ""
                        pendingUri = null
                        pendingId = UUID.randomUUID().toString()
                        error = null

                        scope.launch(start = CoroutineStart.UNDISPATCHED) {
                            val failure = withContext(NonCancellable + Dispatchers.IO) {
                                try {
                                    revocation.request("/api/v1/session", method = "DELETE", callTimeoutMillis = 3_000)
                                    null
                                } catch (failure: Exception) {
                                    if (failure is ApiFailure && failure.resource == R.string.error_session) null
                                    else displayFailure(failure)
                                } finally {
                                    revocation.deactivate()
                                }
                            }
                            if (api == null && failure != null) error = failure
                        }
                    }
                })
            }
        } else {
            val client = api
            val selected = room
            if (client != null && selected != null) RoomVoiceButton(client, selected)
        }
    }) }) { padding ->
        Column(Modifier.fillMaxSize().padding(padding).imePadding().padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Box(Modifier.fillMaxWidth().height(4.dp)) { if (busy || historyLoading || roomsLoading) LinearProgressIndicator(Modifier.fillMaxSize()) }
            if (api != null) ActiveVoiceCall()
            error?.let { failure ->
                val message = if (failure.status == null) stringResource(failure.resource)
                    else stringResource(failure.resource, failure.status)
                Surface(color = MaterialTheme.colorScheme.errorContainer, contentColor = MaterialTheme.colorScheme.onErrorContainer, shape = RoundedCornerShape(12.dp), border = BorderStroke(1.dp, MaterialTheme.colorScheme.error.copy(alpha = 0.25f))) {
                    Row(Modifier.fillMaxWidth().padding(start = 12.dp, end = 4.dp, top = 4.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text(message, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
                        IconButton(enabled = !busy, onClick = { error = null }) { Icon(painterResource(R.drawable.ic_close), contentDescription = stringResource(R.string.dismiss)) }
                    }
                }
            }
            if (api == null) {
                Column(Modifier.weight(1f).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(stringResource(R.string.welcome), style = MaterialTheme.typography.headlineMedium)
                Text(stringResource(R.string.connect_server))
                OutlinedTextField(server, { server = it }, enabled = !busy, label = { Text(stringResource(R.string.server_url)) }, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri), singleLine = true, modifier = Modifier.fillMaxWidth())
                OutlinedTextField(email, { email = it }, enabled = !busy, label = { Text(stringResource(R.string.email)) }, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Email), singleLine = true, modifier = Modifier.fillMaxWidth())
                OutlinedTextField(password, { password = it }, enabled = !busy, label = { Text(stringResource(R.string.password)) }, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password), singleLine = true, visualTransformation = PasswordVisualTransformation(), modifier = Modifier.fillMaxWidth())
                Button(enabled = !busy && password.isNotBlank() && email.isNotBlank(), onClick = { work {
                    val client = createClient(Api.normalize(server), store)
                    try { withContext(Dispatchers.IO) { client.json("/api/v1/session", JSONObject().put("email_address", email.trim()).put("password", password)) } }
                    catch (failure: Exception) { releaseClient(client); throw failure }
                    password = ""; draftOwner = null; roomsLoading = true; api = client
                } }, modifier = Modifier.fillMaxWidth()) { ActionLabel(R.drawable.ic_login, stringResource(R.string.sign_in)) }
            }
            } else if (room == null) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.SpaceBetween) { Text(stringResource(R.string.rooms), style = MaterialTheme.typography.headlineMedium); TextButton(contentPadding = PaddingValues(0.dp), enabled = !busy, onClick = { work { loadRooms(api!!) } }) { ActionLabel(R.drawable.ic_refresh, stringResource(R.string.refresh), iconAfter = true) } }
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Column(Modifier.weight(1f)) {
                        Text(stringResource(R.string.background_mode))
                        Text(stringResource(R.string.background_mode_hint), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    val backgroundModeLabel = stringResource(R.string.background_mode)
                    Switch(modifier = Modifier.semantics { contentDescription = backgroundModeLabel }, checked = backgroundEnabled, enabled = !busy, onCheckedChange = { checked ->
                        if (!checked) BackgroundMode.disable(context)
                        else if (ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) notificationPermission.launch(Manifest.permission.POST_NOTIFICATIONS)
                        else try { BackgroundMode.enable(context) } catch (failure: Exception) { error = displayFailure(failure) }
                    })
                }
                LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) { items(rooms, key = { it.id }) { item ->
                    ElevatedCard(enabled = !busy, onClick = { openRoom(item) }, modifier = Modifier.fillMaxWidth()) {
                        Row(Modifier.fillMaxWidth().padding(16.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            RoomAvatar(api!!, item)
                            Text(item.name, Modifier.weight(1f), style = MaterialTheme.typography.titleMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        }
                    }
                } }
                if (rooms.isEmpty() && !busy && !roomsLoading && error == null) Text(stringResource(R.string.no_rooms))
            } else {
                val selected = room!!
                val picker = key(compositionClient, selected.id) {
                    rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
                        if (uri != null && api === compositionClient && room === selected) {
                            pendingUri = uri
                            pendingId = UUID.randomUUID().toString()
                        }
                    }
                }
                val locale = LocalConfiguration.current.locales[0]
                val authorGroups = remember(messages) { messageGroupStarts(messages) }
                LazyColumn(Modifier.weight(1f).fillMaxWidth(), state = messageListState, reverseLayout = true, verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    items(messages.asReversed(), key = { it.id }) { message ->
                        val own = currentUserId != null && message.authorId == currentUserId
                        BoxWithConstraints(Modifier.fillMaxWidth()) {
                        val bubbleWidth = maxWidth * 0.88f
                        Surface(color = MaterialTheme.colorScheme.surfaceContainer, shape = MaterialTheme.shapes.medium, modifier = Modifier.widthIn(max = bubbleWidth).align(if (own) Alignment.TopEnd else Alignment.TopStart)) {
                            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(5.dp)) {
                                if (message.id in authorGroups) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                    if (!own) UserAvatar(api!!, message.author, message.avatarUrl)
                                    Text(message.author, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = bubbleWidth - 70.dp))
                                    if (own) UserAvatar(api!!, message.author, message.avatarUrl)
                                }
                                if (message.text.isNotEmpty() && message.text != message.attachment?.filename) androidx.compose.foundation.text.selection.SelectionContainer { Text(message.text) }
                                message.attachment?.let { attachment ->
                                    MessageAttachment(api!!, attachment, enabled = !busy, modifier = Modifier.align(if (own) Alignment.End else Alignment.Start), onOpenFile = { work {
                                        val directory = File(context.cacheDir, "downloads").apply { mkdirs() }
                                        val file = File(directory, UUID.randomUUID().toString() + "-" + attachment.filename.substringAfterLast('/').substringAfterLast('\\').take(180))
                                        withContext(Dispatchers.IO) { api!!.download(attachment.url, file) }
                                        val intent = Intent(Intent.ACTION_VIEW).setDataAndType(FileProvider.getUriForFile(context, "${context.packageName}.files", file), attachment.contentType).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                                        context.startActivity(Intent.createChooser(intent, context.getString(R.string.open_attachment)))
                                    } })
                                }
                                val formattedTime = remember(message.time, locale) { messageTimestamp(message.time, locale = locale) }
                                Text(if (formattedTime.isEmpty()) stringResource(R.string.time_unavailable) else formattedTime, modifier = Modifier.align(if (own) Alignment.End else Alignment.Start), style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                        }
                        }
                    }
                    item { if (before != null) TextButton(enabled = !busy && !loadingOlder, onClick = {
                        if (!loadingOlder) {
                            loadingOlder = true
                            error = null
                            historyWork(selected) { client ->
                                try {
                                    historyMutex.withLock {
                                        val cursor = before ?: return@withLock
                                        val older = client.messagePage(selected.id, cursor)
                                        if (room === selected && api === client) {
                                            messages = (older.messages() + messages).distinctBy { it.id }
                                            before = if (older.isNull("before")) null else older.getLong("before")
                                        }
                                    }
                                } finally {
                                    loadingOlder = false
                                }
                            }
                        }
                    }) { ActionLabel(R.drawable.ic_older, stringResource(R.string.load_older)) } }
                }
                pendingUri?.let { Text(stringResource(R.string.attachment_selected), style = MaterialTheme.typography.labelMedium); TextButton(enabled = !busy, onClick = { pendingUri = null; pendingId = UUID.randomUUID().toString() }) { ActionLabel(R.drawable.ic_close, stringResource(R.string.remove_attachment)) } }
                Row(Modifier.fillMaxWidth().padding(bottom = 8.dp), verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedTextField(draft, { draft = it; pendingId = UUID.randomUUID().toString() }, enabled = !busy, label = { Text(stringResource(R.string.message)) }, modifier = Modifier.weight(1f), maxLines = 5, trailingIcon = {
                        IconButton(enabled = !busy, onClick = { picker.launch(arrayOf("*/*")) }) {
                            Icon(painterResource(R.drawable.ic_attach), contentDescription = stringResource(R.string.attach_file))
                        }
                    })
                    FilledIconButton(modifier = Modifier.size(56.dp), shape = RoundedCornerShape(12.dp), enabled = !busy && (draft.isNotBlank() || pendingUri != null), onClick = { work {
                        val client = compositionClient ?: return@work
                        if (api !== client || room !== selected) return@work
                        val uri = pendingUri
                        val body = draft
                        val id = pendingId
                        val receipt = withContext(Dispatchers.IO) {
                            if (uri == null) client.json("/api/v1/rooms/${selected.id}/messages", JSONObject().put("body", body).put("client_message_id", id)) else {
                                val resolver = context.contentResolver
                                var filename = context.getString(R.string.attachment_name)
                                resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) filename = it.getString(0) }
                                val upload = object : RequestBody() {
                                    override fun contentType() = (resolver.getType(uri) ?: "application/octet-stream").toMediaTypeOrNull()
                                    override fun writeTo(sink: BufferedSink) { resolver.openInputStream(uri)?.use { input -> val buffer = ByteArray(8192); while (true) { val count = input.read(buffer); if (count < 0) break; sink.write(buffer, 0, count) } } ?: throw ApiFailure(R.string.error_file_read) }
                                }
                                client.request("/api/v1/rooms/${selected.id}/messages", MultipartBody.Builder().setType(MultipartBody.FORM).addFormDataPart("body", body).addFormDataPart("client_message_id", id).addFormDataPart("attachment", filename, upload).build())
                            }
                        }
                        if (api === client && room === selected && pendingId == id) {
                            draft = ""; pendingUri = null; pendingId = UUID.randomUUID().toString()
                        }
                        if (api === client && room === selected) {
                            val posted = runCatching { JSONObject(receipt).getLong("id") }.getOrNull()
                            historyWork(selected) {
                                refresh(client, selected, posted?.let { setOf(it) })
                                if (api === client && room === selected) messageListState.requestScrollToItem(0)
                            }
                        }
                    } }) { Icon(painterResource(R.drawable.ic_send), contentDescription = stringResource(R.string.send_message), modifier = Modifier.size(20.dp)) }
                }
            }
        }
    }
}

@Composable
internal fun ActionLabel(icon: Int, label: String, modifier: Modifier = Modifier, iconAfter: Boolean = false) {
    Row(modifier = modifier, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        if (!iconAfter) Icon(painterResource(icon), contentDescription = null, modifier = Modifier.size(18.dp))
        Text(label)
        if (iconAfter) Icon(painterResource(icon), contentDescription = null, modifier = Modifier.size(18.dp))
    }
}
