package id.or.oo.pr.engine.a1

const val OUTPUT_CAP = 4096

sealed interface Outcome {
    data class Exited(val code: Int) : Outcome
    data class Signalled(val signal: Int) : Outcome
    data object TimedOut : Outcome
}

fun outcomeOf(status: Int, sentSignal: Int?): Outcome =
    if (sentSignal != null && status == 128 + sentSignal) Outcome.Signalled(sentSignal) else Outcome.Exited(status)

fun capped(text: String): String {
    var bytes = 0
    var end = 0
    while (end < text.length) {
        val next = if (Character.isHighSurrogate(text[end]) && end + 1 < text.length) end + 2 else end + 1
        val size = text.substring(end, next).toByteArray().size
        if (bytes + size > OUTPUT_CAP) break
        bytes += size
        end = next
    }
    return text.substring(0, end)
}

private fun quote(text: String): String = buildString {
    append('"')
    for (c in text) {
        when {
            c == '"' -> append("\\\"")
            c == '\\' -> append("\\\\")
            c == '\n' -> append("\\n")
            c == '\r' -> append("\\r")
            c == '\t' -> append("\\t")
            c < ' ' -> append("\\u%04x".format(c.code))
            else -> append(c)
        }
    }
    append('"')
}

private fun array(items: List<String>): String = items.joinToString(",", "[", "]") { quote(it) }

private fun obj(entries: Map<String, String>): String =
    entries.entries.joinToString(",", "{", "}") { "${quote(it.key)}:${quote(it.value)}" }

data class ResultLine(
    val fixture: String,
    val path: String,
    val binds: String,
    val argv: List<String>,
    val cwd: String,
    val envKeys: List<String>,
    val options: List<String>,
    val outcome: Outcome,
    val stdout: String,
    val stderr: String,
    val readyMs: Long?,
    val durationMs: Long,
    val context: String,
    val seccomp: String,
    val facts: Map<String, String>,
) {
    fun toJson(): String {
        val end = when (outcome) {
            is Outcome.Exited -> "\"exit\":${outcome.code}"
            is Outcome.Signalled -> "\"signal\":${outcome.signal}"
            Outcome.TimedOut -> "\"timeout\":true"
        }
        return "{\"fixture\":${quote(fixture)},\"path\":${quote(path)},\"binds\":${quote(binds)}," +
            "\"argv\":${array(argv)},\"cwd\":${quote(cwd)},\"env_keys\":${array(envKeys)}," +
            "\"options\":${array(options)},$end,\"stdout\":${quote(capped(stdout))}," +
            "\"stderr\":${quote(capped(stderr))},\"ready_ms\":${readyMs ?: "null"}," +
            "\"duration_ms\":$durationMs,\"context\":${quote(context)},\"seccomp\":${quote(seccomp)}," +
            "\"facts\":${obj(facts)}}"
    }
}
