package id.or.oo.pr.session

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import java.io.InputStream
import java.util.UUID

interface ContainerProcess {
    val pid: Int
    val output: InputStream
    fun isAlive(): Boolean
    fun waitFor(): Int
}

sealed interface StartResult {
    data class Started(val instance: String) : StartResult
    data class AlreadyRunning(val instance: String) : StartResult
    data class Failed(val instance: String?, val code: String, val message: String) : StartResult
}

sealed interface StopResult {
    data class Ended(val outcome: Outcome) : StopResult
    data object NotRunning : StopResult
}

data class ContainerStatus(val record: RuntimeRecord?, val log: String)

class ContainerSupervisor(
    private val store: RuntimeStore,
    private val prCli: DistroCommand,
    private val spawn: (args: List<String>) -> ContainerProcess,
    private val proc: ProcFs,
    private val signal: (pid: Int, signal: Int) -> Unit,
    private val self: ProcessIdentity,
    private val uid: Int,
    private val bootId: () -> String?,
    private val clock: () -> Long = System::currentTimeMillis,
    private val newInstance: () -> String = { UUID.randomUUID().toString().replace("-", "") },
    private val mainWaitMs: Long = MAIN_WAIT_MS,
    private val killWaitMs: Long = KILL_WAIT_MS,
    private val pollMs: Long = POLL_MS,
) {

    private val _running = MutableStateFlow<List<String>>(emptyList())
    val running: StateFlow<List<String>> = _running

    suspend fun start(alias: String, options: StartOptions = StartOptions()): StartResult = TODO()

    suspend fun stop(alias: String, graceMs: Long? = null): StopResult = TODO()

    suspend fun stopAll(): List<StopResult> = TODO()

    fun status(alias: String): ContainerStatus = TODO()

    companion object {
        const val MAIN_WAIT_MS = 5_000L
        const val KILL_WAIT_MS = 2_000L
        const val POLL_MS = 20L
        const val QUIT_WAIT_MS = 500L
        const val READER_WAIT_MS = 1_000L
        const val INVALID_NAME = "INVALID_NAME"
        const val RECORD_UNWRITABLE = "RECORD_UNWRITABLE"
        const val PLAN_CANCELLED = "PLAN_CANCELLED"
    }
}
