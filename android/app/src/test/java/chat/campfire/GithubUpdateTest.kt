package chat.campfire

import java.io.ByteArrayOutputStream
import java.io.IOException
import okhttp3.HttpUrl.Companion.toHttpUrl
import org.junit.Assert.*
import org.junit.Test

class GithubUpdateTest {
    @Test fun onlyStableAndroidVersionsMapToOrderedVersionCodes() {
        assertEquals(1_002_003L, androidReleaseVersionCode("android-v1.2.3"))
        assertTrue(androidReleaseVersionCode("android-v1.10.0")!! > androidReleaseVersionCode("android-v1.9.9")!!)
        assertTrue(androidReleaseVersionCode("android-v2.0.0")!! > androidReleaseVersionCode("android-v1.999.999")!!)
        listOf("v1.2.3", "android-v1.2", "android-v01.2.3", "android-v0.0.0", "android-v1.2.3-rc.1",
            "android-v1.2.3+build", "android-v1.1000.0", "android-v2100.0.1").forEach {
            assertNull(it, androidReleaseVersionCode(it))
        }
    }

    @Test fun redirectAllowsOnlyTheOriginalUrlOrAnHttpsGithubAssetHost() {
        val original = "https://github.com/64mb/campfire/releases/download/android-v1.2.3/campfire-android.apk".toHttpUrl()
        assertTrue(isApprovedAssetRedirect(original, original))
        assertTrue(isApprovedAssetRedirect("https://release-assets.githubusercontent.com/package?signature=value".toHttpUrl(), original))
        listOf(
            "http://release-assets.githubusercontent.com/package",
            "https://release-assets.githubusercontent.com:8443/package",
            "https://user@release-assets.githubusercontent.com/package",
            "https://release-assets.githubusercontent.com.evil.test/package",
            "https://another-account.github.io/package",
            "https://github.com/another/project/releases/download/android-v1.2.3/campfire-android.apk"
        ).forEach { assertFalse(it, isApprovedAssetRedirect(it.toHttpUrl(), original)) }
    }

    @Test fun apkStreamRequiresExactSizeAndHash() {
        val data = "abc".toByteArray()
        val sha256 = "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        val output = ByteArrayOutputStream()
        copyVerifiedApk(data.inputStream(), output, 3, sha256)
        assertArrayEquals(data, output.toByteArray())
        assertThrows(IOException::class.java) {
            copyVerifiedApk(data.inputStream(), ByteArrayOutputStream(), 4, sha256)
        }
        assertThrows(IOException::class.java) {
            copyVerifiedApk(data.inputStream(), ByteArrayOutputStream(), 2, sha256)
        }
        assertThrows(IOException::class.java) {
            copyVerifiedApk("abd".byteInputStream(), ByteArrayOutputStream(), 3, sha256)
        }
    }
}
