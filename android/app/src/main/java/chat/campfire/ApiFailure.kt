package chat.campfire

import android.content.ActivityNotFoundException
import java.io.IOException

internal class ApiFailure(val resource: Int, val status: Int? = null) : RuntimeException()

internal fun responseFailure(status: Int, method: String, path: String): ApiFailure = when {
    status != 401 -> ApiFailure(R.string.error_server, status)
    method == "POST" && path == "/api/v1/session" -> ApiFailure(R.string.error_credentials)
    else -> ApiFailure(R.string.error_session)
}

internal fun displayFailure(error: Exception): ApiFailure = when (error) {
    is ApiFailure -> error
    is IllegalArgumentException -> ApiFailure(R.string.error_url)
    is org.json.JSONException -> ApiFailure(R.string.error_response)
    is IOException -> ApiFailure(R.string.error_network)
    is ActivityNotFoundException -> ApiFailure(R.string.error_no_viewer)
    else -> ApiFailure(R.string.error_request)
}
