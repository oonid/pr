package id.or.oo.pr

import android.view.KeyEvent
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import org.connectbot.terminal.ModifierManager
import org.connectbot.terminal.TerminalEmulator

class StickyModifiers : ModifierManager {
    private val ctrlState = MutableStateFlow(false)
    private val altState = MutableStateFlow(false)

    val ctrl: StateFlow<Boolean> = ctrlState
    val alt: StateFlow<Boolean> = altState

    fun toggleCtrl() {
        ctrlState.value = !ctrlState.value
    }

    fun toggleAlt() {
        altState.value = !altState.value
    }

    override fun isCtrlActive() = ctrlState.value

    override fun isAltActive() = altState.value

    override fun isShiftActive() = false

    override fun clearTransients() {
        ctrlState.value = false
        altState.value = false
    }
}

interface KeySink {
    fun paste(text: String)
}

fun TerminalEmulator.asKeySink(): KeySink = object : KeySink {
    override fun paste(text: String) = pasteText(text)
}

enum class RowKey(val label: String) {
    Esc("Esc"),
    Tab("Tab"),
    Ctrl("Ctrl"),
    Alt("Alt"),
    Left("←"),
    Down("↓"),
    Up("↑"),
    Right("→"),
}

fun RowKey.keyCode(): Int? = when (this) {
    RowKey.Esc -> KeyEvent.KEYCODE_ESCAPE
    RowKey.Tab -> KeyEvent.KEYCODE_TAB
    RowKey.Ctrl, RowKey.Alt -> null
    RowKey.Left -> KeyEvent.KEYCODE_DPAD_LEFT
    RowKey.Down -> KeyEvent.KEYCODE_DPAD_DOWN
    RowKey.Up -> KeyEvent.KEYCODE_DPAD_UP
    RowKey.Right -> KeyEvent.KEYCODE_DPAD_RIGHT
}

fun press(key: RowKey, modifiers: StickyModifiers, sendKey: (Int) -> Unit) {
    when (key) {
        RowKey.Ctrl -> modifiers.toggleCtrl()
        RowKey.Alt -> modifiers.toggleAlt()
        else -> key.keyCode()?.let(sendKey)
    }
}

fun clipText(mimeTypes: List<String>, text: CharSequence?): String? =
    if (mimeTypes.any { it.startsWith("text/") } && !text.isNullOrEmpty()) text.toString() else null

fun pasteClip(text: CharSequence?, modifiers: StickyModifiers, sink: KeySink) {
    if (text.isNullOrEmpty()) return
    sink.paste(text.toString())
    modifiers.clearTransients()
}
