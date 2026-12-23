package chat.campfire

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.os.Bundle
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Test

class VoiceExitHistoryTest {
    @Test fun reportNativeExits() {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val context = instrumentation.targetContext
        val manager = context.getSystemService(ActivityManager::class.java)
        // [dumpsys] can show only the length of [processStateSummary]
        val records = manager.getHistoricalProcessExitReasons(context.packageName, 0, 32)
            .filter { it.reason == ApplicationExitInfo.REASON_CRASH_NATIVE }
            .map { exit ->
                val phase = exit.processStateSummary?.decodeToString()
                    ?.takeIf { it.matches(Regex("voice:[a-z-]{1,32}")) } ?: "unknown"
                "native-exit timestampMs=${exit.timestamp} pid=${exit.pid} status=${exit.status} phase=$phase"
            }
        val report = records.joinToString("\n").ifEmpty { "no native exits in the last 32 records" }
        instrumentation.sendStatus(2, Bundle().apply { putString("stream", "\n$report\n") })
    }
}
