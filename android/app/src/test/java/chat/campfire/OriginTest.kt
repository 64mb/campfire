package chat.campfire

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class OriginTest {
    @Test fun normalizesHttpsOrigin() {
        assertEquals("https://chat.example.com", Api.normalize(" https://chat.example.com/ "))
        assertEquals("https://chat.example.com:8443", Api.normalize("https://chat.example.com:8443"))
    }
    @Test fun rejectsUnsafeOrigins() {
        listOf("http://chat.example.com", "https://user:secret@chat.example.com", "https://chat.example.com/path", "https://chat.example.com/?query=1", "https://chat.example.com/#fragment").forEach { value ->
            assertThrows(IllegalArgumentException::class.java) { Api.normalize(value) }
        }
    }
    @Test fun acceptsDebugLoopbackOnly() {
        if (BuildConfig.DEBUG || BuildConfig.BUILD_TYPE == "integration") assertEquals("http://127.0.0.1:3000", Api.normalize("http://127.0.0.1:3000"))
        else assertThrows(IllegalArgumentException::class.java) { Api.normalize("http://127.0.0.1:3000") }
    }
}
