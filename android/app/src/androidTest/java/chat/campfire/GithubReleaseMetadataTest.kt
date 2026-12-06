package chat.campfire

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class GithubReleaseMetadataTest {
    @Test fun choosesHighestNewStableAndroidVersionWithAValidAsset() {
        val releases = JSONArray()
            .put(release("v9.0.0"))
            .put(release("android-v3.0.0").put("draft", true))
            .put(release("android-v2.9.0").put("prerelease", true))
            .put(release("android-v2.8.0", digest = ""))
            .put(release("android-v2.7.0", size = 200L * 1024 * 1024))
            .put(release("android-v2.6.0", url = "https://other.example.test/campfire-android.apk"))
            .put(release("android-v2.5.0", state = "open"))
            .put(release("android-v1.10.0"))
            .put(release("android-v1.9.9"))

        val update = checkNotNull(newestAndroidRelease(releases, 1_009_000))
        assertEquals("1.10.0", update.versionName)
        assertEquals(1_010_000L, update.versionCode)
        assertNull(newestAndroidRelease(releases, update.versionCode))
    }

    private fun release(
        tag: String,
        url: String = "https://github.com/64mb/campfire/releases/download/$tag/campfire-android.apk",
        digest: String = "sha256:${"a".repeat(64)}",
        size: Long = 1024,
        state: String = "uploaded"
    ) = JSONObject().put("tag_name", tag).put("assets", JSONArray().put(JSONObject()
        .put("name", "campfire-android.apk")
        .put("state", state)
        .put("browser_download_url", url)
        .put("digest", digest)
        .put("size", size)))
}
