package id.or.oo.pr

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.material3.Text
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

@Composable
fun KeyRow(modifiers: StickyModifiers, onKey: (RowKey) -> Unit) {
    val ctrl by modifiers.ctrl.collectAsState()
    val alt by modifiers.alt.collectAsState()
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(40.dp)
            .background(Color(0xFF26264a)),
    ) {
        RowKey.entries.forEach { key ->
            val selected = (key == RowKey.Ctrl && ctrl) || (key == RowKey.Alt && alt)
            val toggle = key == RowKey.Ctrl || key == RowKey.Alt
            KeyCell(key.label, key.description(), toggle, selected) { onKey(key) }
        }
    }
}

@Composable
private fun RowScope.KeyCell(
    label: String,
    description: String,
    toggle: Boolean,
    selected: Boolean,
    onClick: () -> Unit,
) {
    Box(
        modifier = Modifier
            .weight(1f)
            .fillMaxHeight()
            .background(if (selected) Color(0xFF3a3a5e) else Color(0xFF26264a))
            .focusProperties { canFocus = false }
            .clearAndSetSemantics {
                contentDescription = description
                role = Role.Button
                if (toggle) stateDescription = if (selected) "On" else "Off"
                onClick { onClick(); true }
            }
            .clickable(
                interactionSource = null,
                indication = ripple(color = Color.White),
                role = Role.Button,
                onClick = onClick,
            ),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, color = Color.White, fontFamily = FontFamily.Monospace, fontSize = 14.sp)
    }
}

private fun RowKey.description() = when (this) {
    RowKey.Left -> "Left"
    RowKey.Down -> "Down"
    RowKey.Up -> "Up"
    RowKey.Right -> "Right"
    else -> label
}
