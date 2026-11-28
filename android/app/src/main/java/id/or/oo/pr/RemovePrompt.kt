package id.or.oo.pr

data class RemovePrompt(val title: String, val text: String)

fun removePrompt(displayName: String, sessionRunning: Boolean): RemovePrompt {
    val base = "This deletes the container and everything in it."
    return RemovePrompt(
        title = "Remove $displayName?",
        text = if (sessionRunning) "$base Its running session will be ended first." else base
    )
}
