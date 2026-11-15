package chat.campfire

import org.junit.Assert.assertEquals
import org.junit.Test

class AvatarInitialsTest {
    @Test fun handlesBlankAndUnicodeNames() {
        assertEquals("?", avatarInitials("  "))
        assertEquals("A", avatarInitials("alice"))
        assertEquals("AL", avatarInitials("  Ada  Byron  Lovelace "))
        assertEquals("ИИ", avatarInitials("иван иванов"))
        assertEquals("😀B", avatarInitials("😀 bob"))
    }
}
