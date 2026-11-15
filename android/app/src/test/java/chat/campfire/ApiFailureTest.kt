package chat.campfire

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ApiFailureTest {
    @Test fun rejectedLoginReportsInvalidCredentials() {
        val failure = responseFailure(401, "POST", "/api/v1/session")
        assertEquals(R.string.error_credentials, failure.resource)
        assertNull(failure.status)
    }

    @Test fun unauthorizedProtectedRequestsReportExpiredSession() {
        listOf("GET" to "/api/v1/session", "DELETE" to "/api/v1/session", "POST" to "/api/v1/messages", "POST" to "/api/v1/session/other").forEach { (method, path) ->
            val failure = responseFailure(401, method, path)
            assertEquals(R.string.error_session, failure.resource)
            assertNull(failure.status)
        }
    }

    @Test fun otherLoginFailuresKeepTheirHttpStatus() {
        listOf(400, 403, 422, 429, 500).forEach { status ->
            val failure = responseFailure(status, "POST", "/api/v1/session")
            assertEquals(R.string.error_server, failure.resource)
            assertEquals(status, failure.status)
        }
    }
}
