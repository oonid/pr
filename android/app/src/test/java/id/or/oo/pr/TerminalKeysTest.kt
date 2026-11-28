package id.or.oo.pr

import android.view.KeyEvent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TerminalKeysTest {
    private class RecordingSink : KeySink {
        val pastes = mutableListOf<String>()

        override fun paste(text: String) {
            pastes += text
        }
    }

    @Test
    fun ctrlIsOneShot() {
        val modifiers = StickyModifiers()
        modifiers.toggleCtrl()
        assertTrue(modifiers.ctrl.value)
        assertTrue(modifiers.isCtrlActive())
        modifiers.clearTransients()
        assertFalse(modifiers.ctrl.value)
    }

    @Test
    fun aSecondTapCancelsCtrl() {
        val modifiers = StickyModifiers()
        modifiers.toggleCtrl()
        modifiers.toggleCtrl()
        assertFalse(modifiers.ctrl.value)
    }

    @Test
    fun aSecondTapCancelsAlt() {
        val modifiers = StickyModifiers()
        modifiers.toggleAlt()
        modifiers.toggleAlt()
        assertFalse(modifiers.alt.value)
        assertFalse(modifiers.isAltActive())
    }

    @Test
    fun altTogglesAndShiftIsNeverActive() {
        val modifiers = StickyModifiers()
        modifiers.toggleAlt()
        assertTrue(modifiers.alt.value)
        assertTrue(modifiers.isAltActive())
        assertFalse(modifiers.isShiftActive())
    }

    @Test
    fun ctrlAndAltToggleAndSendNoKey() {
        val modifiers = StickyModifiers()
        val sent = mutableListOf<Int>()
        press(RowKey.Ctrl, modifiers) { sent += it }
        press(RowKey.Alt, modifiers) { sent += it }
        assertTrue(modifiers.ctrl.value)
        assertTrue(modifiers.alt.value)
        assertTrue(sent.isEmpty())
    }

    @Test
    fun aRowKeySendsItsKeyCodeAndLeavesTheModifiersToTermlib() {
        val modifiers = StickyModifiers()
        val sent = mutableListOf<Int>()
        press(RowKey.Ctrl, modifiers) { sent += it }
        press(RowKey.Up, modifiers) { sent += it }
        assertEquals(listOf(KeyEvent.KEYCODE_DPAD_UP), sent)
        assertTrue(modifiers.ctrl.value)
    }

    @Test
    fun rowKeysMapToAndroidKeyCodes() {
        assertEquals(
            listOf(
                KeyEvent.KEYCODE_ESCAPE,
                KeyEvent.KEYCODE_TAB,
                null,
                null,
                KeyEvent.KEYCODE_DPAD_LEFT,
                KeyEvent.KEYCODE_DPAD_DOWN,
                KeyEvent.KEYCODE_DPAD_UP,
                KeyEvent.KEYCODE_DPAD_RIGHT,
            ),
            RowKey.entries.map { it.keyCode() },
        )
    }

    @Test
    fun theRowIsInOrder() {
        assertEquals(
            listOf("Esc", "Tab", "Ctrl", "Alt", "←", "↓", "↑", "→"),
            RowKey.entries.map { it.label },
        )
    }

    @Test
    fun pasteSendsTheClipText() {
        val sink = RecordingSink()
        pasteClip("ls -la", StickyModifiers(), sink)
        assertEquals(listOf("ls -la"), sink.pastes)
    }

    @Test
    fun anEmptyOrMissingClipPastesNothing() {
        val sink = RecordingSink()
        pasteClip(null, StickyModifiers(), sink)
        pasteClip("", StickyModifiers(), sink)
        assertTrue(sink.pastes.isEmpty())
    }

    @Test
    fun pasteClearsAnArmedCtrlAndAlt() {
        val modifiers = StickyModifiers()
        modifiers.toggleCtrl()
        modifiers.toggleAlt()
        pasteClip("ls", modifiers, RecordingSink())
        assertFalse(modifiers.ctrl.value)
        assertFalse(modifiers.alt.value)
    }

    @Test
    fun aPlainTextClipPastesItsText() {
        assertEquals("ls -la", clipText(listOf("text/plain"), "ls -la"))
    }

    @Test
    fun anImageClipPastesNothing() {
        assertNull(clipText(listOf("image/png"), null))
        assertNull(clipText(listOf("image/png"), "content://media/1"))
    }

    @Test
    fun aUriListClipPastesNothing() {
        assertNull(clipText(listOf("text/uri-list"), null))
    }
}
