package id.or.oo.pr.session

data class ProcessIdentity(val pid: Int, val start: Long)

enum class Desired { RUN, STOP }

enum class Observation { STARTING, LIVE, DRAINING, ENDED }

sealed interface ExitContext {
    data object Reboot : ExitContext
    data class AppExit(val pid: Int, val reason: Int, val status: Int, val description: String?, val timestamp: Long) : ExitContext
}

sealed interface Outcome {
    data class Exited(val code: Int, val signal: Int?) : Outcome
    data class Failed(val code: String, val message: String) : Outcome
    data object Stopped : Outcome
    data object Killed : Outcome
    data class Interrupted(val context: ExitContext?) : Outcome
    data object Unknown : Outcome
}

data class RuntimeRecord(
    val alias: String,
    val instance: String,
    val generation: Long,
    val desired: Desired,
    val observation: Observation,
    val outcome: Outcome?,
    val bootId: String?,
    val uid: Int,
    val app: ProcessIdentity,
    val tracer: ProcessIdentity?,
    val main: ProcessIdentity?,
    val requestedAt: Long,
    val endedAt: Long?,
)

object RuntimeRecordJson {
    const val SCHEMA = 1

    fun encode(record: RuntimeRecord): String = TODO()

    fun decode(text: String): RuntimeRecord? = TODO()
}
