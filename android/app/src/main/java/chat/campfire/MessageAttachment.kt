package chat.campfire

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.media.ExifInterface
import java.util.Locale
import android.util.LruCache
import androidx.compose.foundation.Image
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.sync.withPermit

internal class ImagePreviewCache {
    private val images = object : LruCache<String, Bitmap>(16 * 1024 * 1024) {
        override fun sizeOf(key: String, value: Bitmap) = value.allocationByteCount
    }
    private val rejected = LruCache<String, Boolean>(128)
    fun get(url: String) = images.get(url)
    fun put(url: String, bitmap: Bitmap) { images.put(url, bitmap) }
    fun rejected(url: String) = rejected.get(url) == true
    fun reject(url: String) { rejected.put(url, true) }
    fun clear() { images.evictAll(); rejected.evictAll() }
}

internal fun supportsImagePreview(contentType: String): Boolean = contentType.substringBefore(';').trim().lowercase(Locale.ROOT) in setOf(
    "image/jpeg", "image/png", "image/webp", "image/gif", "image/bmp", "image/heic", "image/heif", "image/avif"
)

@Composable
internal fun MessageAttachment(api: Api, attachment: Attachment, enabled: Boolean, modifier: Modifier = Modifier, onOpenFile: () -> Unit) {
    key(api, attachment.url, attachment.contentType) {
        val cache = api.imagePreviewCache
        var loading by remember { mutableStateOf(supportsImagePreview(attachment.contentType) && cache.get(attachment.url) == null && !cache.rejected(attachment.url)) }
        var expanded by remember { mutableStateOf(false) }
        val bitmap by produceState<Bitmap?>(cache.get(attachment.url)) {
            if (loading) {
                try {
                    value = api.imagePreviewLimiter.withPermit {
                    cache.get(attachment.url)?.let { return@withPermit it }
                    val bytes = api.imageBytes(attachment.url, 20 * 1024 * 1024)
                    withContext(Dispatchers.IO) {
                        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
                        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) { cache.reject(attachment.url); return@withContext null }
                        var sample = 1
                        while (bounds.outWidth / sample > 1536 || bounds.outHeight / sample > 1536) sample *= 2
                        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })?.let { orientImage(it, bytes) }?.also { cache.put(attachment.url, it) }
                    }
                    }
                } catch (error: Exception) {
                    if (error is CancellationException) throw error
                } finally { loading = false }
            }
        }
        val image = bitmap
        val context = LocalContext.current
        Box(modifier) {
            when {
                image != null -> BoxWithConstraints {
                    val ratio = image.width.toFloat() / image.height
                    val width = minOf(maxWidth, 280.dp, 240.dp * ratio)
                    Image(image.asImageBitmap(), contentDescription = attachment.filename, contentScale = ContentScale.Fit,
                        modifier = Modifier.size(width, width / ratio).clip(RoundedCornerShape(8.dp)).clickable(enabled = enabled) { expanded = true })
                }
                loading -> Box(Modifier.size(160.dp, 100.dp), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
                }
                else -> TextButton(enabled = enabled, contentPadding = PaddingValues(0.dp), modifier = Modifier.defaultMinSize(minWidth = 1.dp, minHeight = 48.dp), onClick = onOpenFile) {
                    ActionLabel(R.drawable.ic_file, attachment.filename)
                }
            }
        }
        if (expanded && image != null) {
            val height = LocalConfiguration.current.screenHeightDp.dp * 0.70f
            Dialog(onDismissRequest = { expanded = false }, properties = DialogProperties(usePlatformDefaultWidth = false)) {
                Surface(Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 12.dp), shape = RoundedCornerShape(12.dp)) {
                    Box(Modifier.fillMaxWidth().height(height)) {
                        Image(image.asImageBitmap(), contentDescription = attachment.filename, contentScale = ContentScale.Fit, modifier = Modifier.fillMaxSize())
                        FilledIconButton(onClick = { expanded = false }, modifier = Modifier.align(Alignment.TopEnd).padding(8.dp)) {
                            Icon(painterResource(R.drawable.ic_close), contentDescription = context.getString(R.string.dismiss))
                        }
                    }
                }
            }
        }
    }
}


private fun orientImage(bitmap: Bitmap, bytes: ByteArray): Bitmap {
    val orientation = runCatching {
        bytes.inputStream().use { ExifInterface(it).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL) }
    }.getOrDefault(ExifInterface.ORIENTATION_NORMAL)
    val matrix = Matrix()
    when (orientation) {
        ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> matrix.setScale(-1f, 1f)
        ExifInterface.ORIENTATION_ROTATE_180 -> matrix.setRotate(180f)
        ExifInterface.ORIENTATION_FLIP_VERTICAL -> matrix.setScale(1f, -1f)
        ExifInterface.ORIENTATION_TRANSPOSE -> { matrix.setRotate(90f); matrix.postScale(-1f, 1f) }
        ExifInterface.ORIENTATION_ROTATE_90 -> matrix.setRotate(90f)
        ExifInterface.ORIENTATION_TRANSVERSE -> { matrix.setRotate(-90f); matrix.postScale(-1f, 1f) }
        ExifInterface.ORIENTATION_ROTATE_270 -> matrix.setRotate(-90f)
        else -> return bitmap
    }
    return Bitmap.createBitmap(bitmap, 0, 0, bitmap.width, bitmap.height, matrix, true).also { if (it !== bitmap) bitmap.recycle() }
}
