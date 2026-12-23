package chat.campfire

import kotlinx.coroutines.channels.Channel
import org.json.JSONObject

data class Attachment(val filename: String, val contentType: String, val url: String)
data class Message(val id: Long, val authorId: Long, val author: String, val avatarUrl: String?, val text: String, val time: String, val attachment: Attachment?)

internal fun JSONObject.messages(): List<Message> {
    val rows = getJSONArray("messages")
    return List(rows.length()) { index ->
        val message = rows.getJSONObject(index)
        val author = message.getJSONObject("creator")
        val attachment = message.optJSONObject("attachment")?.let {
            Attachment(it.getString("filename"), it.optString("content_type", "application/octet-stream"), it.getString("url"))
        }
        Message(
            message.getLong("id"), author.getLong("id"), author.getString("name"),
            author.optString("avatar_url").takeIf { it.isNotBlank() && it != "null" },
            message.getJSONObject("body").optString("plain_text"), message.optString("created_at"), attachment,
        )
    }
}

internal data class MessageHistory(val messages: List<Message>, val before: Long?) {
    suspend fun refresh(changedIds: Set<Long>?, fetch: suspend (Long?) -> JSONObject): MessageHistory {
        var page = fetch(null)
        val latest = page.messages()
        var cursor = page.cursor()
        // reuse the prefix only if every change is visible and the two pages overlap
        if (cursor != null && !changedIds.isNullOrEmpty() && latest.map { it.id }.containsAll(changedIds)) {
            val overlap = messages.indexOfFirst { it.id == latest.first().id }
            if (overlap > 0) return MessageHistory(messages.take(overlap) + latest, before)
        }
        val oldest = messages.firstOrNull()
        val pages = ArrayDeque<List<Message>>()
        pages.addFirst(latest)
        val seen = mutableSetOf<Long>()
        while (cursor != null && oldest != null && pages.first().isNotEmpty()) {
            val first = pages.first().first()
            if (first.id == oldest.id || first.time < oldest.time || (first.time == oldest.time && first.id < oldest.id)) break
            if (!seen.add(cursor)) throw ApiFailure(R.string.error_response)
            page = fetch(cursor)
            pages.addFirst(page.messages())
            cursor = page.cursor()
        }
        return MessageHistory(pages.flatten().distinctBy { it.id }, cursor)
    }

    private fun JSONObject.cursor() = if (isNull("before")) null else getLong("before")
}

internal class HistoryEvents {
    private val ready = Channel<Unit>(Channel.CONFLATED)
    private var ids: MutableSet<Long>? = mutableSetOf()

    @Synchronized fun changed(id: Long?) {
        // a confirmation, unknown change or overflow requires a full reconciliation
        if (id == null || ids?.size == 40) ids = null else ids?.add(id)
        ready.trySend(Unit)
    }

    suspend fun awaitChange() = ready.receiveCatching().isSuccess

    @Synchronized fun takeChanges(): Set<Long>? {
        ready.tryReceive()
        return ids.also { ids = mutableSetOf() }
    }

    fun close() { ready.close() }
}
