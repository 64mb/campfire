package chat.campfire

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.Locale

class ImagePreviewTest {
    @Test fun acceptsRasterImagesAndRejectsSvgOrDocuments() {
        assertTrue(supportsImagePreview("image/jpeg"))
        assertTrue(supportsImagePreview("IMAGE/PNG; charset=binary"))
        assertFalse(supportsImagePreview("image/svg+xml"))
        assertFalse(supportsImagePreview("application/pdf"))
        assertFalse(supportsImagePreview("application/octet-stream"))
        val previous = Locale.getDefault()
        try { Locale.setDefault(Locale.forLanguageTag("tr")); assertTrue(supportsImagePreview("IMAGE/GIF")) } finally { Locale.setDefault(previous) }
    }
}
