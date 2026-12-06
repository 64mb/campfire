package chat.campfire

import android.content.Context
import android.content.pm.PackageManager
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.MessageDigest
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import okhttp3.Call
import okhttp3.Callback
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import org.json.JSONArray
import org.json.JSONException

private const val REPOSITORY = "64mb/campfire"
private const val APK_NAME = "campfire-android.apk"
private const val PAGE_SIZE = 30
private const val MAX_PAGES = 3
private const val MAX_REDIRECTS = 5
private const val MAX_METADATA_BYTES = 4L * 1024 * 1024
private const val MAX_APK_BYTES = 128L * 1024 * 1024
private val stableTag = Regex("""android-v(0|[1-9][0-9]{0,3})\.(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,2})""")
private val digestFormat = Regex("sha256:[0-9a-f]{64}")
private val assetHosts = setOf("release-assets.githubusercontent.com", "objects.githubusercontent.com", "github-releases.githubusercontent.com")

internal data class GithubRelease(
    val versionName: String,
    val versionCode: Long,
    internal val assetUrl: HttpUrl,
    internal val size: Long,
    internal val digest: String
)

internal class GithubUpdater(context: Context) {
    private val context = context.applicationContext
    private val packageManager get() = context.packageManager
    private val signingFlags = PackageManager.PackageInfoFlags.of(PackageManager.GET_SIGNING_CERTIFICATES.toLong())
    private val network = OkHttpClient.Builder()
        .followRedirects(false)
        .followSslRedirects(false)
        .callTimeout(90, TimeUnit.SECONDS)
        .build()

    suspend fun check(): GithubRelease? {
        if (BuildConfig.DEBUG) return null
        val installed = packageManager.getPackageInfo(context.packageName, signingFlags).longVersionCode
        var latest: GithubRelease? = null
        for (page in 1..MAX_PAGES) {
            val url = "https://api.github.com/repos/$REPOSITORY/releases?per_page=$PAGE_SIZE&page=$page".toHttpUrl()
            val releases = network.read(Request.Builder().url(url)
                .header("Accept", "application/vnd.github+json")
                .build()) { response ->
                val body = response.body
                if (!response.isSuccessful || body == null || body.contentLength() > MAX_METADATA_BYTES) {
                    throw IOException("Could not read GitHub releases (HTTP ${response.code})")
                }
                val bytes = ByteArrayOutputStream()
                body.byteStream().copyBoundedTo(bytes, MAX_METADATA_BYTES)
                try {
                    JSONArray(bytes.toString(Charsets.UTF_8.name()))
                } catch (error: JSONException) {
                    throw IOException("Invalid GitHub releases response", error)
                }
            }
            val candidate = newestAndroidRelease(releases, installed)
            if (candidate != null && candidate.versionCode > (latest?.versionCode ?: installed)) latest = candidate
            if (releases.length() < PAGE_SIZE) break
        }
        return latest
    }

    suspend fun download(release: GithubRelease): File = withContext(Dispatchers.IO) {
        if (BuildConfig.DEBUG) throw IOException("App updates require a release build")
        val tag = "android-v${release.versionName}"
        if (androidReleaseVersionCode(tag) != release.versionCode ||
            release.assetUrl != expectedAssetUrl(tag) ||
            release.size !in 1..MAX_APK_BYTES || !digestFormat.matches(release.digest)
        ) {
            throw IOException("Invalid Campfire release asset")
        }
        val directory = File(context.cacheDir, "updates")
        if (!directory.mkdirs() && !directory.isDirectory) throw IOException("Could not create update directory")
        val apk = File.createTempFile("campfire-", ".apk", directory)
        try {
            downloadAsset(release, apk)
            verifyArchive(release, apk)
            ensureActive()
            val hash = release.digest.substringAfter(':')
            val target = File(directory, "campfire-android-${release.versionName}-$hash.apk")
            Files.move(apk.toPath(), target.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
            target
        } finally {
            apk.delete()
        }
    }

    private suspend fun downloadAsset(release: GithubRelease, apk: File) {
        var url = release.assetUrl
        repeat(MAX_REDIRECTS + 1) {
            val redirect = network.read(Request.Builder().url(url).build()) { response ->
                if (response.code in setOf(301, 302, 303, 307, 308)) {
                    val location = response.header("Location")?.let(url::resolve)
                    if (location == null || !isApprovedAssetRedirect(location, release.assetUrl)) {
                        throw IOException("Unexpected GitHub asset redirect")
                    }
                    location
                } else {
                    val body = response.body
                    if (!response.isSuccessful || body == null) {
                        throw IOException("Could not download update (HTTP ${response.code})")
                    }
                    val length = body.contentLength()
                    if (length >= 0 && length != release.size) throw IOException("Unexpected APK length")
                    body.byteStream().use { input ->
                        apk.outputStream().use { output -> copyVerifiedApk(input, output, release.size, release.digest) }
                    }
                    null
                }
            }
            url = redirect ?: return
        }
        throw IOException("Too many GitHub asset redirects")
    }

    private fun verifyArchive(release: GithubRelease, apk: File) {
        val installed = packageManager.getPackageInfo(context.packageName, signingFlags)
        val candidate = packageManager.getPackageArchiveInfo(apk.absolutePath, signingFlags)
            ?: throw IOException("Downloaded file is not a signed APK")
        if (candidate.packageName != installed.packageName || candidate.versionName != release.versionName ||
            candidate.longVersionCode != release.versionCode || candidate.longVersionCode <= installed.longVersionCode
        ) {
            throw IOException("Downloaded APK package or version does not match the update")
        }
        val installedSigners = installed.signingInfo?.apkContentsSigners?.toSet().orEmpty()
        val candidateSigners = candidate.signingInfo?.apkContentsSigners?.toSet().orEmpty()
        if (installedSigners.isEmpty() || candidateSigners != installedSigners) {
            throw IOException("Downloaded APK does not match the installed signing certificate")
        }
    }
}

internal fun androidReleaseVersionCode(tag: String): Long? {
    val version = stableTag.matchEntire(tag)?.groupValues ?: return null
    val code = version[1].toLong() * 1_000_000 + version[2].toLong() * 1_000 + version[3].toLong()
    return code.takeIf { it in 1..2_100_000_000L }
}

internal fun newestAndroidRelease(releases: JSONArray, installedVersionCode: Long): GithubRelease? {
    var latest: GithubRelease? = null
    for (index in 0 until releases.length()) {
        val release = releases.optJSONObject(index) ?: continue
        if (release.optBoolean("draft") || release.optBoolean("prerelease")) continue
        val tag = release.optString("tag_name")
        val code = androidReleaseVersionCode(tag) ?: continue
        if (code <= (latest?.versionCode ?: installedVersionCode)) continue
        val assets = release.optJSONArray("assets") ?: continue
        for (assetIndex in 0 until assets.length()) {
            val asset = assets.optJSONObject(assetIndex) ?: continue
            if (asset.optString("name") != APK_NAME || asset.optString("state") != "uploaded") continue
            val url = asset.optString("browser_download_url").toHttpUrlOrNull()
            val size = asset.optLong("size")
            val digest = asset.optString("digest")
            if (url == null || url != expectedAssetUrl(tag) || size !in 1..MAX_APK_BYTES || !digestFormat.matches(digest)) continue
            latest = GithubRelease(tag.removePrefix("android-v"), code, url, size, digest)
            break
        }
    }
    return latest
}

private fun expectedAssetUrl(tag: String): HttpUrl =
    "https://github.com/$REPOSITORY/releases/download/$tag/$APK_NAME".toHttpUrl()

internal fun isApprovedAssetRedirect(url: HttpUrl, original: HttpUrl): Boolean =
    url.scheme == "https" && url.port == 443 && url.username.isEmpty() && url.password.isEmpty() &&
        url.fragment == null && (url == original || url.host in assetHosts)

internal fun copyVerifiedApk(input: InputStream, output: OutputStream, size: Long, expectedDigest: String) {
    val digest = MessageDigest.getInstance("SHA-256")
    val count = input.copyBoundedTo(output, size) { buffer, length -> digest.update(buffer, 0, length) }
    val actualDigest = digest.digest().joinToString("", prefix = "sha256:") { "%02x".format(it) }
    if (count != size || actualDigest != expectedDigest) throw IOException("APK checksum or size did not match the release")
}

private fun InputStream.copyBoundedTo(
    output: OutputStream,
    limit: Long,
    onRead: (ByteArray, Int) -> Unit = { _, _ -> }
): Long {
    val buffer = ByteArray(DEFAULT_BUFFER_SIZE)
    var count = 0L
    while (true) {
        val length = read(buffer)
        if (length < 0) return count
        count += length
        if (count > limit) throw IOException("Update exceeded the download size limit")
        onRead(buffer, length)
        output.write(buffer, 0, length)
    }
}

private suspend fun <T> OkHttpClient.read(request: Request, consume: (Response) -> T): T =
    suspendCancellableCoroutine { continuation ->
        val call = newCall(request)
        continuation.invokeOnCancellation { call.cancel() }
        call.enqueue(object : Callback {
            override fun onFailure(call: Call, e: IOException) = continuation.resumeWithException(e)

            override fun onResponse(call: Call, response: Response) {
                try {
                    continuation.resume(response.use(consume))
                } catch (error: Exception) {
                    continuation.resumeWithException(error)
                }
            }
        })
    }
