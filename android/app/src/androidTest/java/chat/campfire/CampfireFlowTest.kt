package chat.campfire

import android.Manifest
import android.app.Activity
import android.app.LocaleManager
import android.app.Notification
import android.app.NotificationManager
import android.app.Instrumentation.ActivityResult
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.os.LocaleList
import android.view.WindowManager
import androidx.activity.compose.LocalActivityResultRegistryOwner
import androidx.activity.compose.setContent
import androidx.activity.result.ActivityResultRegistry
import androidx.activity.result.ActivityResultRegistryOwner
import androidx.activity.result.contract.ActivityResultContract
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.test.*
import androidx.core.app.ActivityOptionsCompat
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.core.content.FileProvider
import androidx.core.content.IntentCompat
import androidx.lifecycle.Lifecycle
import androidx.test.core.app.ActivityScenario
import androidx.test.espresso.Espresso.closeSoftKeyboard
import androidx.test.espresso.intent.Intents
import androidx.test.espresso.intent.matcher.IntentMatchers.hasAction
import androidx.test.espresso.intent.rule.IntentsRule
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import java.io.File
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import kotlinx.coroutines.test.StandardTestDispatcher
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Rule
import org.junit.Test

class CampfireFlowTest {
    // keep recomposition on the test clock when a network response resumes on a worker thread
    @OptIn(ExperimentalTestApi::class)
    @get:Rule val compose = createEmptyComposeRule(effectContext = StandardTestDispatcher())
    @get:Rule val intents = IntentsRule()
    @get:Rule val permission = GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS)

    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val manager get() = context.getSystemService(NotificationManager::class.java)
    private lateinit var server: TestCampfireServer
    private lateinit var scenario: ActivityScenario<MainActivity>
    private lateinit var activityContext: MainActivity
    private lateinit var activityLaunchIntent: Intent

    @Before fun start() {
        instrumentation.runOnMainSync { BackgroundMode.disable(context) }
        SessionStore(context).clear()
        context.getSharedPreferences("message_cursors", Context.MODE_PRIVATE).edit().clear().commit()
        server = TestCampfireServer(tls = true)
        scenario = ActivityScenario.launch(MainActivity::class.java)
        scenario.onActivity {
            activityContext = it
            activityLaunchIntent = it.intent
            it.window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
    }

    @After fun stop() {
        try {
            if (::scenario.isInitialized) {
                if (::activityLaunchIntent.isInitialized) {
                    // restore [activityLaunchIntent] so [ActivityScenario] recognizes lifecycle events after notification navigation
                    instrumentation.runOnMainSync { activityContext.intent = activityLaunchIntent }
                }
                scenario.close()
            }
        } finally {
            try {
                instrumentation.runOnMainSync { BackgroundMode.disable(context) }
                SessionStore(context).clear()
            } finally {
                if (::server.isInitialized) server.close()
            }
        }
    }

    @Test fun restoredDraftBelongsOnlyToItsOriginalRoom() {
        beginSignedIn()
        scrollToText("General").performClick()
        waitForText("Latest from General")
        val draft = "Private draft for General"
        field(R.string.message).performTextInput(draft)
        closeSoftKeyboard()

        scenario.recreate()
        scenario.onActivity { activityContext = it }
        waitForText("General")
        scrollToText("General").performClick()
        waitForText("Latest from General")
        field(R.string.message).assertTextContains(draft)

        scenario.recreate()
        scenario.onActivity { activityContext = it }
        waitForText("General")
        scrollToText("Projects").performClick()
        waitForText("Latest from Projects")
        description(R.string.send_message).assertIsNotEnabled()
        compose.onNodeWithText(draft).assertDoesNotExist()
    }

    @Test fun loginRoomNavigationPaginationFailedSendRetryAndSignOut() {
        server.confirmSubscriptions.set(false)
        text(R.string.sign_in).assertIsDisplayed().assertIsNotEnabled()
        fillSignIn("wrong password")
        text(R.string.sign_in).performClick()
        waitForText(activityContext.getString(R.string.error_credentials))
        description(R.string.dismiss).performClick()

        field(R.string.password).performTextReplacement("password")
        closeSoftKeyboard()
        text(R.string.sign_in).performClick()
        waitForText("General")
        assertEquals("wrong password", server.signIns.awaitRequest().getString("password"))
        assertEquals("reader@example.test", server.signIns.awaitRequest().getString("email_address"))

        text(R.string.refresh).performClick()
        compose.waitUntil(10_000) {
            compose.onAllNodes(hasText("General") and isEnabled()).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("General").performClick()
        waitForText("Latest from General")
        scrollToText(activityContext.getString(R.string.load_older)).performClick()
        waitForText("Older from General")

        val draft = "Test send and retry"
        field(R.string.message).performTextInput(draft)
        closeSoftKeyboard()
        server.failNextMessage.set(true)
        description(R.string.send_message).performClick()
        waitForText(activityContext.getString(R.string.error_server, 500))
        field(R.string.message).assertTextContains(draft)
        val failed = JSONObject(server.submissions.awaitRequest().body.readUtf8())
        assertEquals(draft, failed.getString("body"))
        description(R.string.send_message).performClick()
        compose.onNode(hasText(draft) and !hasSetTextAction()).waitForDisplay()
        val retried = JSONObject(server.submissions.awaitRequest().body.readUtf8())
        assertEquals(failed.getString("client_message_id"), retried.getString("client_message_id"))
        assertEquals(draft, retried.getString("body"))
        description(R.string.send_message).assertIsNotEnabled()

        val composer = compose.onNode(hasSetTextAction() and isEnabled())
        composer.waitForDisplay()
        composer.performTextInput("unsent draft")
        closeSoftKeyboard()
        text(R.string.back).performClick()
        waitForText("Projects")
        scrollToText("Projects").performClick()
        waitForText("Latest from Projects")
        compose.onNodeWithText(draft).assertDoesNotExist()
        compose.onNodeWithText("unsent draft").assertDoesNotExist()
        scenario.onActivity { it.onBackPressedDispatcher.onBackPressed() }
        waitForText("General")
        description(R.string.more_actions).performClick()
        text(R.string.sign_out).performClick()
        text(R.string.sign_in).waitForDisplay()
        assertEquals("DELETE", server.signOuts.awaitRequest().method)
        assertNull(SessionStore(context).load())
    }

    @Test fun signOutStopsBackgroundMessagesAndAllowsSigningInAgain() {
        beginSignedIn()
        val previousCookie = server.sessionCookie
        startBackgroundMessages()

        description(R.string.more_actions).performClick()
        text(R.string.sign_out).performClick()
        text(R.string.sign_in).waitForDisplay()
        assertEquals(previousCookie, server.signOuts.awaitRequest().getHeader("Cookie"))
        compose.waitUntil(10_000) { !BackgroundMode.enabled.value && ongoingNotification() == null }
        assertNull(SessionStore(context).load())
        description(R.string.background_mode).assertDoesNotExist()
        compose.onNodeWithText("General").assertDoesNotExist()

        field(R.string.password).performTextReplacement("password")
        closeSoftKeyboard()
        text(R.string.sign_in).performClick()
        waitForText("General")
        description(R.string.background_mode).assertIsOff()
        assertNotEquals(previousCookie, server.sessionCookie)
        assertEquals(server.origin, SessionStore(context).load()?.first)
    }

    @Test fun signOutWithExpiredSessionDoesNotShowErrorOrRestoreSession() {
        beginSignedIn()
        val previousCookie = server.sessionCookie
        server.expireSession()

        description(R.string.more_actions).performClick()
        text(R.string.sign_out).performClick()
        text(R.string.sign_in).waitForDisplay()
        assertEquals(previousCookie, server.signOuts.awaitRequest().getHeader("Cookie"))
        description(R.string.dismiss).assertDoesNotExist()
        assertNull(SessionStore(context).load())

        scenario.recreate()
        scenario.onActivity { activityContext = it }
        text(R.string.sign_in).waitForDisplay()
        compose.onNodeWithText("General").assertDoesNotExist()
        assertNull(SessionStore(context).load())
    }

    @Test fun signOutClearsSavedSessionBeforeSlowResponse() {
        beginSignedIn()
        server.signOutDelayMillis = 2_500
        val previousCookie = server.sessionCookie
        description(R.string.more_actions).performClick()
        text(R.string.sign_out).performClick()
        assertEquals(previousCookie, server.signOuts.awaitRequest().getHeader("Cookie"))
        assertNull(SessionStore(context).load())

        scenario.recreate()
        scenario.onActivity { activityContext = it }
        text(R.string.sign_in).waitForDisplay()
        compose.onNodeWithText("General").assertDoesNotExist()
        assertNull(SessionStore(context).load())
    }

    @Test fun notificationOpensAnotherRoomWhileOlderMessagesArePending() {
        beginSignedIn()
        scrollToText("General").performClick()
        waitForText("Latest from General")
        val gate = CountDownLatch(1)
        server.olderResponseGate = gate
        try {
            scrollToText(activityContext.getString(R.string.load_older)).performClick()
            server.olderRequests.awaitRequest()
            scenario.onActivity { activity ->
                activity.startActivity(Intent(activity, MainActivity::class.java)
                    .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
                    .putExtra(BackgroundMessagingService.ROOM_ID, 2L))
            }
            waitForText("Latest from Projects")
            description(R.string.attach_file).assertIsEnabled()
        } finally {
            gate.countDown()
        }
        compose.onNodeWithText("Older from General").assertDoesNotExist()
    }

    @Test fun lateSendFailureStaysInTheOriginalRoom() {
        server.confirmSubscriptions.set(false)
        beginSignedIn()
        scrollToText("General").performClick()
        waitForText("Latest from General")
        field(R.string.message).performTextInput("General only")
        closeSoftKeyboard()
        server.failNextMessage.set(true)
        val gate = CountDownLatch(1)
        server.messageResponseGate = gate
        try {
            description(R.string.send_message).performClick()
            server.submissions.awaitRequest()
            scenario.onActivity { activity ->
                activity.startActivity(Intent(activity, MainActivity::class.java)
                    .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
                    .putExtra(BackgroundMessagingService.ROOM_ID, 2L))
            }
            waitForText("Latest from Projects")
        } finally {
            gate.countDown()
        }
        compose.waitUntil(10_000) {
            compose.onAllNodes(hasContentDescription(activityContext.getString(R.string.attach_file)) and isEnabled())
                .fetchSemanticsNodes().isNotEmpty()
        }
        description(R.string.dismiss).assertDoesNotExist()
        description(R.string.send_message).assertIsNotEnabled()
    }

    @Test fun latePickerResultDoesNotAttachToAnotherRoom() {
        beginSignedIn()
        val store = SessionStore(context)
        val saved = checkNotNull(store.load())
        val client = Api(saved.first, store, saved.second)
        val requested = mutableStateOf<Long?>(1L)
        var pickerCode = -1
        val owner = object : ActivityResultRegistryOwner {
            override val activityResultRegistry = object : ActivityResultRegistry() {
                override fun <I, O> onLaunch(
                    requestCode: Int, contract: ActivityResultContract<I, O>, input: I, options: ActivityOptionsCompat?
                ) {
                    pickerCode = requestCode
                }
            }
        }
        val state = mutableStateOf<Api?>(client)
        try {
            scenario.onActivity { activity ->
                activity.setContent {
                    CompositionLocalProvider(LocalActivityResultRegistryOwner provides owner) {
                        Campfire(state, { _, _ -> error("Already signed in") }, {}, requested.value) { requested.value = null }
                    }
                }
            }
            waitForText("Latest from General")
            description(R.string.attach_file).performClick()
            compose.runOnIdle {
                assertTrue(pickerCode >= 0)
                requested.value = 2L
            }
            waitForText("Latest from Projects")
            compose.runOnIdle {
                val result = Intent().setData(android.net.Uri.parse("content://test/general.txt"))
                owner.activityResultRegistry.dispatchResult(pickerCode, Activity.RESULT_OK, result)
            }
            text(R.string.attachment_selected).assertDoesNotExist()
            description(R.string.send_message).assertIsNotEnabled()
        } finally {
            client.deactivate()
        }
    }

    @Test fun filePickerRemovalMultipartUploadAndDownloadChooser() {
        beginSignedIn()
        compose.onNodeWithText("General").performClick()
        waitForText("agenda.txt")

        val downloads = File(context.cacheDir, "downloads").apply { mkdirs() }
        val upload = File(downloads, "test-upload.txt").apply { writeText("Upload contents") }
        try {
            val uri = FileProvider.getUriForFile(context, "${context.packageName}.files", upload)
            Intents.intending(hasAction(Intent.ACTION_OPEN_DOCUMENT))
                .respondWith(ActivityResult(Activity.RESULT_OK, Intent().setData(uri)))
            description(R.string.attach_file).performClick()
            text(R.string.attachment_selected).waitForDisplay()
            text(R.string.remove_attachment).performClick()
            text(R.string.attachment_selected).assertDoesNotExist()
            description(R.string.send_message).assertIsNotEnabled()

            description(R.string.attach_file).performClick()
            text(R.string.attachment_selected).waitForDisplay()
            description(R.string.send_message).performClick()
            val request = server.submissions.awaitRequest()
            assertTrue(request.getHeader("Content-Type")!!.startsWith("multipart/form-data;"))
            val body = request.body.readUtf8()
            assertTrue(body.contains("name=\"client_message_id\""))
            assertTrue(body.contains("name=\"attachment\"; filename=\"test-upload.txt\""))
            assertTrue(body.contains("Upload contents"))
            waitForText("test-upload.txt")
            text(R.string.attachment_selected).assertDoesNotExist()

            Intents.intending(hasAction(Intent.ACTION_CHOOSER)).respondWith(ActivityResult(Activity.RESULT_CANCELED, null))
            val agenda = hasText("agenda.txt") and isEnabled()
            compose.waitUntil(10_000) { compose.onAllNodes(agenda).fetchSemanticsNodes().isNotEmpty() }
            compose.onNode(agenda).performClick()
            assertEquals(server.sessionCookie, server.downloadedFiles.awaitRequest().getHeader("Cookie"))
            compose.waitUntil(10_000) { Intents.getIntents().any { it.action == Intent.ACTION_CHOOSER } }
            val chooser = Intents.getIntents().single { it.action == Intent.ACTION_CHOOSER }
            val viewer = checkNotNull(IntentCompat.getParcelableExtra(chooser, Intent.EXTRA_INTENT, Intent::class.java))
            assertEquals(Intent.ACTION_VIEW, viewer.action)
            assertEquals("text/plain", viewer.type)
            assertTrue(viewer.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION != 0)
            val downloaded = checkNotNull(viewer.data)
            assertEquals("${context.packageName}.files", downloaded.authority)
            assertEquals("Agenda contents", context.contentResolver.openInputStream(downloaded)!!.bufferedReader().use { it.readText() })
        } finally {
            downloads.listFiles()?.filter { it.name.endsWith("-agenda.txt") }?.forEach { it.delete() }
            upload.delete()
        }
    }

    @Test fun switchingOffBackgroundMessagesKeepsTheSignedInActivityOpen() {
        beginSignedIn()
        startBackgroundMessages()

        description(R.string.background_mode).performClick()
        assertBackgroundMessagesStopped()
    }

    @Test fun rapidBackgroundSwitchTapsKeepMessagesOffAfterReopening() {
        beginSignedIn()
        val toggle = description(R.string.background_mode)
        val label = hasContentDescription(activityContext.getString(R.string.background_mode))
        repeat(10) {
            toggle.assertIsOff().performTouchInput { click() }
            compose.waitUntil(3_000) { compose.onAllNodes(label and isOn()).fetchSemanticsNodes().isNotEmpty() }
            toggle.assertIsOn().performTouchInput { click() }
            compose.waitUntil(3_000) { compose.onAllNodes(label and isOff()).fetchSemanticsNodes().isNotEmpty() }
        }
        assertBackgroundMessagesStopped()
        scenario.recreate()
        scenario.onActivity { activityContext = it }
        waitForText("General")
        description(R.string.background_mode).assertIsOff()
        assertNull(ongoingNotification())
    }

    @Test fun stoppingWhileBackgroundServiceIsStartingKeepsTheSignedInActivityOpen() {
        beginSignedIn()
        scenario.onActivity {
            BackgroundMode.enable(it)
            BackgroundMode.disable(it)
        }
        assertBackgroundMessagesStopped()
        assertEquals(1L, server.subscriptions.awaitRequest().identifier.getLong("room_id"))
        assertTrue(server.subscriptions.isEmpty())
    }

    @Test fun quicklyReenablingBackgroundMessagesKeepsTheNewConnectionActive() {
        beginSignedIn()
        val original = startBackgroundMessages()

        scenario.onActivity {
            BackgroundMode.disable(it)
            BackgroundMode.enable(it)
        }
        val restarted = awaitBackgroundConnection()
        assertNotSame(original.socket, restarted.socket)
        server.publishProjectMessage(restarted.socket)
        compose.waitUntil(10_000) {
            manager.activeNotifications.any { it.notification.category == Notification.CATEGORY_MESSAGE }
        }
        description(R.string.background_mode).assertIsOn().performClick()
        assertBackgroundMessagesStopped()
    }

    @Test fun switchingLanguagesKeepsTheSignedInActivityAndBackgroundConnection() {
        beginSignedIn()
        val subscription = startBackgroundMessages()
        val locales = context.getSystemService(LocaleManager::class.java)
        val original = locales.applicationLocales
        try {
            listOf(
                R.string.language_ru to LocaleList.forLanguageTags("ru"),
                R.string.language_en to LocaleList.forLanguageTags("en"),
                R.string.language_system to LocaleList.getEmptyLocaleList()
            ).forEach { (entry, preferred) ->
                description(R.string.language).performClick()
                text(entry).performClick()
                val applied = if (preferred.isEmpty) locales.systemLocales else preferred
                compose.waitUntil(10_000) { locales.applicationLocales == preferred }
                refreshResumedActivity(applied)
                val resources = context.createConfigurationContext(Configuration(context.resources.configuration).apply {
                    setLocales(applied)
                }).resources
                waitForText(resources.getString(R.string.rooms))
                compose.onNodeWithContentDescription(resources.getString(R.string.background_mode)).assertIsOn()
                assertNotNull(ongoingNotification())
            }
            server.publishProjectMessage(subscription.socket)
            compose.waitUntil(10_000) {
                manager.activeNotifications.any { it.notification.category == Notification.CATEGORY_MESSAGE }
            }
            assertTrue(server.subscriptions.isEmpty())
            assertEquals(server.origin, SessionStore(context).load()?.first)
            scrollToText("General").performClick()
            waitForText("Latest from General")
        } finally {
            instrumentation.runOnMainSync { locales.applicationLocales = original }
        }
    }

    @Test fun switchingLanguagesTranslatesAnExistingSignInError() {
        fillSignIn("wrong password")
        text(R.string.sign_in).performClick()
        text(R.string.error_credentials).waitForDisplay()
        val locales = context.getSystemService(LocaleManager::class.java)
        val original = locales.applicationLocales
        try {
            listOf(R.string.language_ru to "ru", R.string.language_en to "en").forEach { (entry, tag) ->
                description(R.string.language).performClick()
                text(entry).performClick()
                val applied = LocaleList.forLanguageTags(tag)
                refreshResumedActivity(applied)
                val resources = context.createConfigurationContext(Configuration(context.resources.configuration).apply {
                    setLocales(applied)
                }).resources
                waitForText(resources.getString(R.string.error_credentials))
            }
            assertEquals(1, server.signIns.size)
        } finally {
            instrumentation.runOnMainSync { locales.applicationLocales = original }
        }
    }

    @Test fun backgroundToggleNotificationRoomNavigationAndStopAction() {
        beginSignedIn()

        val subscription = startBackgroundMessages()
        server.publishProjectMessage(subscription.socket)
        compose.waitUntil(10_000) {
            manager.activeNotifications.any { it.notification.category == Notification.CATEGORY_MESSAGE }
        }
        val message = manager.activeNotifications.single { it.notification.category == Notification.CATEGORY_MESSAGE }.notification
        assertEquals("New project update", message.extras.getCharSequence(Notification.EXTRA_TEXT).toString())
        message.contentIntent.send()
        waitForText("New project update")
        text(R.string.back).performClick()
        waitForText("General")

        val stop = checkNotNull(ongoingNotification()).actions.single()
        assertEquals(activityContext.getString(R.string.background_stop), stop.title.toString())
        stop.actionIntent.send()
        assertBackgroundMessagesStopped()
    }

    private fun startBackgroundMessages(): TestCampfireServer.Subscription {
        val background = description(R.string.background_mode)
        background.assertIsOff().performClick()
        val subscription = awaitBackgroundConnection()
        val enabled = hasContentDescription(activityContext.getString(R.string.background_mode)) and isOn()
        compose.waitUntil(10_000) { compose.onAllNodes(enabled).fetchSemanticsNodes().isNotEmpty() }
        background.assertIsOn()
        return subscription
    }

    private fun refreshResumedActivity(locales: LocaleList) {
        compose.waitUntil(10_000) {
            if (scenario.state != Lifecycle.State.RESUMED) return@waitUntil false
            var applied = false
            scenario.onActivity {
                if (it.lifecycle.currentState == Lifecycle.State.RESUMED && it.resources.configuration.locales[0] == locales[0]) {
                    activityContext = it
                    it.window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                    applied = true
                }
            }
            applied
        }
    }

    private fun <T> LinkedBlockingQueue<T>.awaitRequest(): T {
        // blocking the test thread here would also stop the Compose clock
        compose.waitUntil(10_000) { isNotEmpty() }
        return remove()
    }

    private fun awaitBackgroundConnection(): TestCampfireServer.Subscription {
        val subscriptions = listOf(server.subscriptions.awaitRequest(), server.subscriptions.awaitRequest())
        assertEquals(setOf(1L, 2L), subscriptions.map { it.identifier.getLong("room_id") }.toSet())
        compose.waitUntil(10_000) {
            ongoingNotification()?.extras?.getCharSequence(Notification.EXTRA_TEXT)?.toString() ==
                activityContext.getString(R.string.background_connected)
        }
        return subscriptions.first()
    }

    private fun assertBackgroundMessagesStopped() {
        val disabled = hasContentDescription(activityContext.getString(R.string.background_mode)) and isOff()
        compose.waitUntil(10_000) {
            !BackgroundMode.enabled.value && ongoingNotification() == null &&
                compose.onAllNodes(disabled).fetchSemanticsNodes().isNotEmpty()
        }
        scenario.onActivity {
            assertSame(activityContext, it)
            assertEquals(Lifecycle.State.RESUMED, it.lifecycle.currentState)
        }
        description(R.string.background_mode).assertIsOff()
        assertEquals(server.origin, SessionStore(context).load()?.first)
        assertTrue(server.signOuts.isEmpty())
        scrollToText("General").performClick()
        waitForText("Latest from General")
    }

    private fun beginSignedIn() {
        fillSignIn("password")
        text(R.string.sign_in).performClick()
        waitForText("General")
    }

    private fun fillSignIn(password: String) {
        field(R.string.server_url).performTextInput(server.origin)
        field(R.string.email).performTextInput("reader@example.test")
        field(R.string.password).performTextInput(password)
        closeSoftKeyboard()
    }

    private fun ongoingNotification(): Notification? =
        manager.activeNotifications.map { it.notification }.singleOrNull { it.category == Notification.CATEGORY_SERVICE }

    private fun text(id: Int) = compose.onNodeWithText(activityContext.getString(id))
    private fun description(id: Int) = compose.onNodeWithContentDescription(activityContext.getString(id))
    private fun field(id: Int) = compose.onNode(hasSetTextAction() and hasText(activityContext.getString(id)))

    private fun waitForText(value: String) {
        compose.onNodeWithText(value).waitForDisplay()
    }

    private fun scrollToText(value: String): SemanticsNodeInteraction {
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText(value))
        return compose.onNodeWithText(value)
    }

    private fun SemanticsNodeInteraction.waitForDisplay() {
        compose.waitUntil(10_000) { isDisplayed() }
    }
}
