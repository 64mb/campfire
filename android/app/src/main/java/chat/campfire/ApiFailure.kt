package chat.campfire

import android.content.Context
import android.content.ActivityNotFoundException
import java.io.IOException

internal class ApiFailure(val resource: Int, val status: Int? = null) : RuntimeException()

internal fun localizedError(context: Context, error: Exception): String = when (error) {
    is ApiFailure -> if (error.status != null) context.getString(error.resource, error.status) else context.getString(error.resource)
    is IllegalArgumentException -> context.getString(R.string.error_url)
    is org.json.JSONException -> context.getString(R.string.error_response)
    is IOException -> context.getString(R.string.error_network)
    is ActivityNotFoundException -> context.getString(R.string.error_no_viewer)
    else -> context.getString(R.string.error_request)
}
