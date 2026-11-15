package chat.campfire

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BackgroundPolicyTest {
    @Test fun suppressesHistoricalOwnAndVisibleMessages() {
        assertFalse(shouldNotifyMessage(100, null, 2, 1, 5, null))
        assertFalse(shouldNotifyMessage(100, 100, 2, 1, 5, null))
        assertFalse(shouldNotifyMessage(99, 100, 2, 1, 5, null))
        assertFalse(shouldNotifyMessage(101, 100, 1, 1, 5, null))
        assertFalse(shouldNotifyMessage(101, 100, 2, 1, 5, 5))
        assertTrue(shouldNotifyMessage(101, 100, 2, 1, 5, 6))
        assertTrue(shouldNotifyMessage(101, 100, 2, 1, 5, null))
    }
}
