package id.or.oo.pr.session

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference
import kotlin.concurrent.thread

class ProcessRunner(
    private val parentPid: Int,
    private val signal: (pid: Int, signal: Int) -> Unit,
    private val processes: ProotProcesses = ProotProcesses(),
    private val stopWaitMs: Long = STOP_WAIT_MS,
) : CommandRunner {

    override suspend fun run(cmd: List<String>, env: Map<String, String>, onLine: (String) -> Unit): Int {
        val open = AtomicBoolean(true)
        val started = CompletableDeferred<Process?>()
        val code = AtomicReference<Int>()
        val exit = CompletableDeferred<Int>()
        thread(isDaemon = true, name = "process-output") {
            runCatching {
                val pb = ProcessBuilder(cmd)
                pb.environment().putAll(env)
                pb.redirectErrorStream(true)
                val proc = pb.start()
                started.complete(proc)
                proc.outputStream.close()
                proc.inputStream.bufferedReader().use { reader ->
                    var line = reader.readLine()
                    while (line != null) {
                        if (open.get()) onLine(line)
                        line = reader.readLine()
                    }
                }
                proc.waitFor().also(code::set)
            }.fold(exit::complete) {
                started.complete(null)
                exit.completeExceptionally(it)
            }
        }

        try {
            return exit.await()
        } catch (e: Throwable) {
            if (e is CancellationException) code.get()?.let { return it }
            val natural = withContext(NonCancellable) {
                started.await()?.let { proc ->
                    val natural = if (proc.isAlive) null else proc.exitValue()
                    if (natural == null) {
                        val stopped = CompletableDeferred<Unit>()
                        thread(isDaemon = true, name = "process-stop") {
                            try {
                                stop(proc, cmd)
                            } finally {
                                stopped.complete(Unit)
                            }
                        }
                        stopped.await()
                        if (withTimeoutOrNull(stopWaitMs) { exit.join() } == null) proc.inputStream.close()
                    } else {
                        proc.inputStream.close()
                    }
                    natural
                }
            }
            open.set(false)
            if (e is CancellationException) natural?.let { return it }
            throw e
        }
    }

    private fun stop(proc: Process, cmd: List<String>) {
        runCatching {
            val roots = processPid(proc)?.let(::listOf) ?: processes.children(parentPid, cmd)
            fun reaped(pid: Int) = pid in roots && !proc.isAlive
            val targets = processes.cancelTargets(roots)
            targets.members.sortedBy { it in targets.tracers }.forEach { if (!reaped(it)) signal(it, SIGTERM) }
            proc.destroy()
            if (gone(stopWaitMs) { proc.isAlive || processes.alive(targets.members.toSet()) }) return@runCatching
            val quit = targets.tracers.filter { !reaped(it) && processes.alive(setOf(it)) }
            quit.forEach { signal(it, SIGQUIT) }
            gone(QUIT_WAIT_MS) { processes.alive(quit.toSet()) }
            val again = processes.cancelTargets(roots.filterNot(::reaped) + (targets.tracers - roots.toSet()))
            val tracers = targets.tracers + again.tracers
            (targets.members + again.members).distinct()
                .filter { processes.alive(setOf(it)) }
                .sortedBy { if (it in roots) 2 else if (it in tracers) 1 else 0 }
                .forEach { if (!reaped(it)) signal(it, SIGKILL) }
            proc.destroyForcibly()
            proc.waitFor(stopWaitMs, TimeUnit.MILLISECONDS)
        }
    }

    private fun gone(waitMs: Long, running: () -> Boolean): Boolean {
        val deadline = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(waitMs)
        while (running()) {
            if (deadline - System.nanoTime() <= 0) return false
            Thread.sleep(POLL_MS)
        }
        return true
    }

    companion object {
        const val STOP_WAIT_MS = 2_000L
        const val QUIT_WAIT_MS = 500L
        private const val POLL_MS = 20L
        private const val SIGTERM = 15
        private const val SIGQUIT = 3
        private const val SIGKILL = 9
        private val PID = Regex("""\bpid=(\d+)""")

        internal fun pidIn(description: String): Int? = PID.find(description)?.groupValues?.get(1)?.toIntOrNull()
    }
}

internal fun processPid(proc: Process): Int? =
    runCatching { (Process::class.java.getMethod("pid").invoke(proc) as Long).toInt() }.getOrNull()
        ?: ProcessRunner.pidIn(proc.toString())
