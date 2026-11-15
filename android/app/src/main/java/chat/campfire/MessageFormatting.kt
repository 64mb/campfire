package chat.campfire

import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale

internal fun messageGroupStarts(messages: List<Message>): Set<Long> = buildSet {
    var previousAuthor: Long? = null
    for (message in messages) {
        if (previousAuthor != message.authorId) add(message.id)
        previousAuthor = message.authorId
    }
}

internal fun messageTimestamp(
    raw: String,
    zone: ZoneId = ZoneId.systemDefault(),
    today: LocalDate = LocalDate.now(zone),
    locale: Locale = Locale.getDefault()
): String = runCatching {
    val timestamp = Instant.parse(raw).atZone(zone)
    val pattern = when {
        timestamp.toLocalDate() == today -> "HH:mm"
        timestamp.year == today.year -> "d MMM, HH:mm"
        else -> "d MMM yyyy, HH:mm"
    }
    timestamp.format(DateTimeFormatter.ofPattern(pattern, locale))
}.getOrDefault("")
