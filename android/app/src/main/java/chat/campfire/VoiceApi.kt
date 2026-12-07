package chat.campfire

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

internal data class VoiceStatus(
    val available: Boolean,
    val enabled: Boolean,
    val canManage: Boolean,
    val participants: List<VoiceParticipant>,
    val iceServers: List<VoiceIceServer>,
    val peerActive: Boolean?,
)

internal data class VoiceParticipant(val userId: Long, val name: String, val slot: Int)

internal class VoiceIceServer(val urls: List<String>, val username: String?, val credential: String?)

internal class VoiceJoin(val id: String, val sdp: String, val slot: Int)

internal suspend fun Api.voiceStatus(roomId: Long, peerId: String? = null): VoiceStatus {
    val path = "$origin/rooms/$roomId/voice".toHttpUrl().newBuilder()
    if (peerId != null) path.addQueryParameter("peer_id", peerId)
    val response = JSONObject(voiceRequest(path.build().toString()))
    val participants = response.getJSONArray("participants")
    val iceServers = response.getJSONArray("ice_servers")
    return VoiceStatus(
        available = response.getBoolean("available"),
        enabled = response.getBoolean("enabled"),
        canManage = response.getBoolean("can_manage"),
        participants = List(participants.length()) { index ->
            val participant = participants.getJSONObject(index)
            VoiceParticipant(participant.getLong("user_id"), participant.getString("name"), participant.getInt("slot"))
        },
        iceServers = List(iceServers.length()) { index ->
            val ice = iceServers.getJSONObject(index)
            val urls = when (val value = ice.get("urls")) {
                is String -> listOf(value)
                is JSONArray -> List(value.length()) { value.getString(it) }
                else -> throw JSONException("Invalid voice ICE URLs")
            }
            VoiceIceServer(
                urls = urls,
                username = if (ice.isNull("username")) null else ice.getString("username"),
                credential = if (ice.isNull("credential")) null else ice.getString("credential"),
            )
        },
        peerActive = if (response.isNull("peer_active")) null else response.getBoolean("peer_active"),
    )
}

internal suspend fun Api.setRoomVoice(roomId: Long, enabled: Boolean) {
    voiceRequest("/rooms/$roomId/voice", "PATCH", JSONObject().put("enabled", enabled))
}

internal suspend fun Api.joinVoice(roomId: Long, offer: String): VoiceJoin {
    val response = JSONObject(voiceRequest("/rooms/$roomId/voice/join", "POST", JSONObject().put("sdp", offer)))
    return VoiceJoin(response.getString("id"), response.getString("sdp"), response.getInt("slot"))
}

internal suspend fun Api.leaveVoice(roomId: Long, peerId: String) {
    val url = "$origin/rooms/$roomId/voice/peers".toHttpUrl().newBuilder().addPathSegment(peerId).build()
    voiceRequest(url.toString(), "DELETE")
}

private suspend fun Api.voiceRequest(path: String, method: String = "GET", data: JSONObject? = null): String =
    withContext(Dispatchers.IO) {
        request(path, data?.toString()?.toRequestBody("application/json".toMediaType()), method, callTimeoutMillis = 8_000)
    }
