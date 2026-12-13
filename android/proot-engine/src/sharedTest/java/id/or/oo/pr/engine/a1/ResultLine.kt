package id.or.oo.pr.engine.a1

const val OUTPUT_CAP = 4096

sealed interface Outcome {
    data class Exited(val code: Int) : Outcome
    data class Signalled(val signal: Int) : Outcome
    data object TimedOut : Outcome
}

fun outcomeOf(status: Int, sentSignal: Int?): Outcome = TODO()

fun capped(text: String): String = TODO()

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
    fun toJson(): String = TODO()
}
