package id.or.oo.pr.session

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.io.File
import java.io.InputStream
import java.io.RandomAccessFile
import java.util.UUID
import kotlin.concurrent.thread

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

sealed interface ExecResult {
    data class Ended(val instance: String, val outcome: Outcome, val log: String) : ExecResult
    data class Failed(val instance: String?, val code: String, val message: String) : ExecResult
    data object NotRunning : ExecResult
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
    private val scope: CoroutineScope = CoroutineScope(SupervisorJob() + Dispatchers.IO),
) : ManagedContainers {

    private class Run(
        var record: RuntimeRecord,
        val process: ContainerProcess,
        val log: ContainerLog,
        val stopSignal: Int,
        val graceMs: Long,
        val parent: Run? = null,
    ) {
        val exit = CompletableDeferred<Int>()
        val result = CompletableDeferred<Outcome>()
        var stopping = false
        var unresolved = false
        var draining = false
        val execs = LinkedHashSet<Run>()
        var stop: Deferred<Outcome>? = null
    }

    private sealed interface Admission {
        data class Refused(val result: ExecResult) : Admission
        class Admitted(val run: Run) : Admission
    }

    private val lock = Any()
    private val aliasLocks = HashMap<String, Mutex>()
    private val runs = HashMap<String, Run>()
    private val processes = ProotProcesses(proc)

    private val _running = MutableStateFlow<List<String>>(emptyList())
    override val running: StateFlow<List<String>> = _running

    suspend fun start(alias: String, options: StartOptions = StartOptions()): StartResult {
        if (!RuntimeStore.validAlias(alias)) return StartResult.Failed(null, INVALID_NAME, alias)
        return withContext(Dispatchers.IO) { aliasLock(alias).withLock { startLocked(alias, options) } }
    }

    override suspend fun stop(alias: String, graceMs: Long?): StopResult {
        if (!RuntimeStore.validAlias(alias)) return StopResult.NotRunning
        return scope.async { aliasLock(alias).withLock { stopLocked(alias, graceMs) } }.await()
    }

    suspend fun exec(alias: String, argv: List<String>, options: ExecOptions = ExecOptions()): ExecResult {
        if (!RuntimeStore.validAlias(alias)) return ExecResult.Failed(null, INVALID_NAME, alias)
        if (argv.isEmpty()) return ExecResult.Failed(null, NO_COMMAND, "")
        var admitted: Run? = null
        try {
            val admission = withContext(Dispatchers.IO) {
                aliasLock(alias).withLock { admit(alias, argv, options) { admitted = it } }
            }
            val run = when (admission) {
                is Admission.Refused -> return admission.result
                is Admission.Admitted -> admission.run
            }
            return when (val outcome = run.result.await()) {
                is Outcome.Failed -> ExecResult.Failed(run.record.instance, outcome.code, outcome.message)
                else -> ExecResult.Ended(run.record.instance, outcome, run.log.tail())
            }
        } catch (e: CancellationException) {
            admitted?.let { withContext(NonCancellable) { stopping(it).await() } }
            throw e
        }
    }

    suspend fun stopAll(): List<StopResult> = coroutineScope {
        synchronized(lock) { runs.keys.toList() }.map { async { stop(it) } }.awaitAll()
    }

    fun status(alias: String): ContainerStatus {
        if (!RuntimeStore.validAlias(alias)) return ContainerStatus(null, "")
        synchronized(lock) { runs[alias]?.let { return ContainerStatus(it.record, it.log.tail()) } }
        val record = store.records(alias).lastOrNull { it.role == Role.MAIN } ?: return ContainerStatus(null, "")
        return ContainerStatus(record, tailOf(store.logFile(alias, record.instance)))
    }

    private suspend fun startLocked(alias: String, options: StartOptions): StartResult {
        synchronized(lock) { runs[alias] }?.let { return StartResult.AlreadyRunning(it.record.instance) }
        val unfinished = store.records(alias).filter { it.observation != Observation.ENDED }
        (unfinished.lastOrNull { it.role == Role.MAIN } ?: unfinished.lastOrNull())
            ?.let { return StartResult.AlreadyRunning(it.instance) }
        val record = RuntimeRecord(
            alias, newInstance(), store.nextGeneration(alias), Desired.RUN, Observation.STARTING, null,
            bootId(), uid, self, null, null, clock(), null,
        )
        try {
            store.write(record)
        } catch (e: Exception) {
            return StartResult.Failed(record.instance, RECORD_UNWRITABLE, e.message ?: e.javaClass.simpleName)
        }
        val lines = ArrayList<String>()
        val plan = try {
            prCli.run(ContainerLaunch.planArgs(alias, options)) { lines += it }
            ContainerLaunch.parsePlan(lines.joinToString("\n"))
        } catch (e: Exception) {
            if (e is CancellationException) {
                fail(record, PLAN_CANCELLED, "")
                throw e
            }
            LaunchPlan.Error(ContainerLaunch.PLAN_UNREADABLE, e.message ?: e.javaClass.simpleName)
        }
        val ready = when (plan) {
            is LaunchPlan.Error -> return fail(record, plan.code, plan.message)
            is LaunchPlan.Ready -> plan
        }
        val stopSignal = ContainerLaunch.stopSignal(ready.stopSignal)
            ?: return fail(record, ContainerLaunch.STOP_SIGNAL_UNSUPPORTED, ready.stopSignal.orEmpty())
        val process = try {
            spawn(ContainerLaunch.launchArgs(alias, options))
        } catch (e: Exception) {
            return fail(record, ContainerLaunch.SPAWN_FAILED, e.message ?: e.javaClass.simpleName)
        }
        val tracer = ProcessIdentity(process.pid, proc.stat(process.pid)?.let(::startTime) ?: 0L)
        val run = Run(record.copy(tracer = tracer), process, ContainerLog(store.logFile(alias, record.instance)), stopSignal, options.graceMs)
        synchronized(lock) {
            runs[alias] = run
            update(run, run.record)
            _running.value = runs.keys.sorted()
        }
        watch(run) { status, lastLine ->
            if (run.unresolved) {
                finish(alias, run, Outcome.Killed)
            } else if (!run.stopping) {
                finish(alias, run, ContainerLaunch.exitOutcome(status, lastLine))
                run.draining = true
                run.execs.toList().forEach(::stopping)
            }
        }
        val main = awaitMain(run)
        synchronized(lock) {
            if (main != null && !run.exit.isCompleted && run.record.observation == Observation.STARTING) {
                update(run, run.record.copy(observation = Observation.LIVE, main = main))
            }
            val outcome = run.record.outcome
            if (outcome is Outcome.Failed) return StartResult.Failed(record.instance, outcome.code, outcome.message)
        }
        return StartResult.Started(record.instance)
    }

    private suspend fun admit(alias: String, argv: List<String>, options: ExecOptions, onSpawned: (Run) -> Unit): Admission {
        val main = synchronized(lock) {
            runs[alias]?.takeIf { !it.draining && it.record.observation == Observation.LIVE }
        } ?: return Admission.Refused(ExecResult.NotRunning)
        val record = RuntimeRecord(
            alias, newInstance(), main.record.generation, Desired.RUN, Observation.STARTING, null,
            bootId(), uid, self, null, null, clock(), null, Role.EXEC, main.record.instance,
        )
        try {
            store.write(record)
        } catch (e: Exception) {
            return Admission.Refused(ExecResult.Failed(record.instance, RECORD_UNWRITABLE, e.message ?: e.javaClass.simpleName))
        }
        val process = try {
            spawn(ContainerLaunch.execArgs(alias, argv, options))
        } catch (e: Exception) {
            val message = e.message ?: e.javaClass.simpleName
            fail(record, ContainerLaunch.SPAWN_FAILED, message)
            return Admission.Refused(ExecResult.Failed(record.instance, ContainerLaunch.SPAWN_FAILED, message))
        }
        val tracer = ProcessIdentity(process.pid, proc.stat(process.pid)?.let(::startTime) ?: 0L)
        val run = Run(
            record.copy(tracer = tracer), process, ContainerLog(store.logFile(alias, record.instance)),
            ContainerLaunch.SIGTERM, options.graceMs, main,
        )
        val drainNow = synchronized(lock) {
            main.execs += run
            update(run, run.record)
            main.draining
        }
        onSpawned(run)
        watch(run) { status, lastLine ->
            if (run.unresolved) {
                finish(alias, run, Outcome.Killed)
            } else if (!run.stopping) {
                finish(alias, run, ContainerLaunch.exitOutcome(status, lastLine))
            }
        }
        if (drainNow) stopping(run)
        val guest = awaitMain(run)
        synchronized(lock) {
            if (guest != null && !run.exit.isCompleted && run.record.observation == Observation.STARTING) {
                update(run, run.record.copy(observation = Observation.LIVE, main = guest))
            }
        }
        return Admission.Admitted(run)
    }

    private suspend fun awaitMain(run: Run): ProcessIdentity? = withTimeoutOrNull(mainWaitMs) {
        while (!run.exit.isCompleted) {
            val main = processes.shells(run.process.pid).firstNotNullOfOrNull { pid ->
                proc.stat(pid)?.let(::startTime)?.let { ProcessIdentity(pid, it) }
            }
            if (main != null) return@withTimeoutOrNull main
            delay(pollMs)
        }
        null
    }

    private fun watch(run: Run, onExit: (status: Int, lastLine: String?) -> Unit) {
        val reader = thread(isDaemon = true, name = "container-log") {
            val buffer = ByteArray(BUFFER)
            runCatching {
                run.process.output.use { input ->
                    while (true) {
                        val n = input.read(buffer)
                        if (n < 0) break
                        run.log.write(buffer, 0, n)
                    }
                }
            }
        }
        thread(isDaemon = true, name = "container-wait") {
            val status = runCatching { run.process.waitFor() }.getOrDefault(-1)
            reader.join(READER_WAIT_MS)
            val lastLine = run.log.lastLine()
            run.log.close()
            synchronized(lock) {
                onExit(status, lastLine)
                run.exit.complete(status)
            }
        }
    }

    private suspend fun stopLocked(alias: String, graceMs: Long?): StopResult {
        val (run, execs) = synchronized(lock) {
            val current = runs[alias] ?: return StopResult.NotRunning
            current.draining = true
            if (current.record.observation != Observation.ENDED) {
                current.stopping = true
                update(current, current.record.copy(desired = Desired.STOP, observation = Observation.DRAINING))
            }
            current to current.execs.map(::stopping)
        }
        execs.awaitAll()
        synchronized(lock) {
            if (run.record.observation == Observation.ENDED) return StopResult.Ended(run.record.outcome ?: Outcome.Unknown)
        }
        return StopResult.Ended(terminate(alias, run, graceMs ?: run.graceMs))
    }

    private fun stopping(run: Run): Deferred<Outcome> = synchronized(lock) {
        run.stop ?: scope.async { stopExec(run) }.also { run.stop = it }
    }

    private suspend fun stopExec(run: Run): Outcome {
        synchronized(lock) {
            if (run.record.observation == Observation.ENDED) return run.record.outcome ?: Outcome.Unknown
            run.stopping = true
            update(run, run.record.copy(desired = Desired.STOP, observation = Observation.DRAINING))
        }
        return terminate(run.record.alias, run, run.graceMs)
    }

    private suspend fun terminate(alias: String, run: Run, graceMs: Long): Outcome {
        signalMain(run, run.stopSignal)
        if (exited(run, graceMs)) return end(alias, run, Outcome.Stopped)
        signalMain(run, ContainerLaunch.SIGKILL)
        if (exited(run, killWaitMs)) return end(alias, run, Outcome.Killed)
        if (run.process.isAlive()) quitThenKill(run.process.pid, processes, QUIT_WAIT_MS, run.process::isAlive, signal)
        if (exited(run, killWaitMs)) return end(alias, run, Outcome.Killed)
        synchronized(lock) {
            if (run.exit.isCompleted) {
                finish(alias, run, Outcome.Killed)
                return Outcome.Killed
            }
            run.unresolved = true
            update(run, run.record.copy(outcome = Outcome.Unknown))
            run.result.complete(Outcome.Unknown)
        }
        return Outcome.Unknown
    }

    private fun signalMain(run: Run, number: Int) {
        val main = run.record.main ?: return
        val stat = proc.stat(main.pid) ?: return
        if (startTime(stat) != main.start || parentPid(stat) != run.process.pid) return
        signal(main.pid, number)
    }

    private suspend fun exited(run: Run, waitMs: Long): Boolean =
        withTimeoutOrNull(waitMs) { run.exit.await() } != null

    private fun end(alias: String, run: Run, outcome: Outcome): Outcome {
        synchronized(lock) { finish(alias, run, outcome) }
        return outcome
    }

    private fun finish(alias: String, run: Run, outcome: Outcome) {
        update(run, run.record.copy(observation = Observation.ENDED, outcome = outcome, endedAt = clock()))
        run.result.complete(outcome)
        val main = run.parent?.also { it.execs.remove(run) } ?: run
        if (main.record.observation == Observation.ENDED && main.execs.isEmpty() && runs[alias] === main) {
            runs.remove(alias)
            _running.value = runs.keys.sorted()
        }
        runCatching { store.prune(alias) }
    }

    private fun update(run: Run, record: RuntimeRecord) {
        run.record = record
        runCatching { store.write(record) }
    }

    private fun fail(record: RuntimeRecord, code: String, message: String): StartResult {
        runCatching {
            store.write(record.copy(observation = Observation.ENDED, outcome = Outcome.Failed(code, message), endedAt = clock()))
            store.prune(record.alias)
        }
        return StartResult.Failed(record.instance, code, message)
    }

    private fun aliasLock(alias: String): Mutex = synchronized(lock) { aliasLocks.getOrPut(alias) { Mutex() } }

    private fun tailOf(file: File): String = runCatching {
        RandomAccessFile(file, "r").use { raf ->
            val size = minOf(raf.length(), ContainerLog.TAIL.toLong()).toInt()
            raf.seek(raf.length() - size)
            String(ByteArray(size).also { raf.readFully(it) })
        }
    }.getOrDefault("")

    companion object {
        const val MAIN_WAIT_MS = 5_000L
        const val KILL_WAIT_MS = 2_000L
        const val POLL_MS = 20L
        const val QUIT_WAIT_MS = 500L
        const val READER_WAIT_MS = 1_000L
        const val INVALID_NAME = "INVALID_NAME"
        const val RECORD_UNWRITABLE = "RECORD_UNWRITABLE"
        const val PLAN_CANCELLED = "PLAN_CANCELLED"
        const val NO_COMMAND = "NO_COMMAND"
        private const val BUFFER = 8192
    }
}
