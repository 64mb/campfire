package chat.campfire

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.util.Locale

internal class AvatarCache {
    private val images = object : LruCache<String, Bitmap>(2 * 1024 * 1024) {
        override fun sizeOf(key: String, value: Bitmap) = value.allocationByteCount
    }
    private val rejected = LruCache<String, Boolean>(128)
    fun rejected(url: String) = rejected.get(url) == true
    fun reject(url: String) { rejected.put(url, true) }
    fun clear() { images.evictAll(); rejected.evictAll() }
    fun get(url: String) = images.get(url)
    fun put(url: String, bitmap: Bitmap) { images.put(url, bitmap) }
}

internal fun avatarInitials(name: String): String = name.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }.let { words ->
    if (words.isEmpty()) "?" else (listOf(words.first()) + words.drop(1).takeLast(1)).joinToString("") {
        String(Character.toChars(it.codePointAt(0)))
    }.uppercase(Locale.ROOT)
}

@Composable
internal fun UserAvatar(api: Api, name: String, url: String?, size: Dp = 36.dp) {
    val cache = api.avatarCache
    val bitmap by produceState<Bitmap?>(initialValue = url?.let(cache::get), api, url) {
        value = url?.let(cache::get)
        if (url != null && value == null && !cache.rejected(url)) {
            try {
                val bytes = api.avatarBytes(url)
                value = withContext(Dispatchers.IO) {
                    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
                    if (bounds.outWidth <= 0 || bounds.outHeight <= 0) { cache.reject(url); return@withContext null }
                    var sample = 1
                    while (bounds.outWidth / sample > 144 || bounds.outHeight / sample > 144) sample *= 2
                    val options = BitmapFactory.Options().apply { inSampleSize = sample }
                    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)?.also { cache.put(url, it) }
                }
            } catch (e: Exception) { if (e is CancellationException) throw e }
        }
    }
    Surface(shape = RoundedCornerShape(if (size < 28.dp) 4.dp else 8.dp), color = MaterialTheme.colorScheme.secondaryContainer, modifier = Modifier.size(size)) {
        Box(contentAlignment = Alignment.Center) {
            val image = bitmap
            if (image != null) Image(image.asImageBitmap(), contentDescription = null, contentScale = ContentScale.Crop, modifier = Modifier.size(size))
            else Text(avatarInitials(name), color = MaterialTheme.colorScheme.onSecondaryContainer, style = if (size < 28.dp) MaterialTheme.typography.labelSmall.copy(fontSize = 8.sp) else MaterialTheme.typography.labelMedium)
        }
    }
}

@Composable
internal fun RoomAvatar(api: Api, room: Room) {
    if (room.avatars.size <= 1) {
        val avatar = room.avatars.firstOrNull()
        UserAvatar(api, avatar?.name ?: room.name, avatar?.url)
    } else if (room.avatars.size == 2) {
        Row(Modifier.size(36.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(2.dp)) {
            room.avatars.forEach { avatar -> UserAvatar(api, avatar.name, avatar.url, size = 17.dp) }
        }
    } else {
        Column(Modifier.size(36.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            room.avatars.chunked(2).forEach { row ->
                Row(horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                    row.forEach { avatar -> UserAvatar(api, avatar.name, avatar.url, size = 17.dp) }
                }
            }
        }
    }
}
