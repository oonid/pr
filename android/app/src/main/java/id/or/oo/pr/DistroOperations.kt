package id.or.oo.pr

import id.or.oo.pr.session.DistroCommand
import id.or.oo.pr.session.ManagedContainers
import id.or.oo.pr.session.ManagedSession
import id.or.oo.pr.session.SessionManager
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

enum class EndState { Completed, Failed, Cancelled }

fun DistroOperations.Operation.endState(): EndState? = when {
    running -> null
    cancelled -> EndState.Cancelled
    failed -> EndState.Failed
    else -> EndState.Completed
}

class DistroOperations(
    private val command: DistroCommand,
    private val sessions: SessionManager,
    private val managed: ManagedContainers,
    private val scope: CoroutineScope,
    private val isInstalled: (String) -> Boolean,
    private val isUnfinished: (String) -> Boolean,
    private val unfinishedNames: () -> Set<String>,
    private val endTimeoutMs: Long = ManagedSession.END_TIMEOUT_MS,
) {
    enum class Kind(val label: String) { Install("Installing"), Remove("Removing"), Test("Testing") }

    data class Operation(
        val kind: Kind,
        val alias: String,
        val displayName: String,
        val lines: List<String>,
        val running: Boolean,
        val custom: Boolean = false,
        val exitCode: Int? = null,
        val cancelled: Boolean = false,
        val failed: Boolean = false,
    )

    private val lock = Any()
    private var job: Job? = null
    private var task: SessionManager.Task? = null
    private val _operation = MutableStateFlow<Operation?>(null)
    val operation: StateFlow<Operation?> = _operation

    fun install(alias: String, displayName: String, source: String): Boolean =
        start(Operation(Kind.Install, alias, displayName, emptyList(), true)) {
            installing(alias, listOf("install", source, "--override-alias", alias))
        }

    fun installCustom(source: String, alias: String): Boolean {
        val ref = source.trim()
        val override = alias.trim()
        if (ref.isEmpty()) return false
        if (override.isNotEmpty() && !isValidOverrideAlias(override)) {
            val lines = listOf(
                "ERROR: Invalid alias '$override'.",
                "Alias must start with an alphanumeric character and use only [A-Za-z0-9_.+-].",
            )
            return post(Operation(Kind.Install, override, ref, lines, running = false, custom = true, failed = true))
        }
        val args = listOf("install", ref) + if (override.isEmpty()) emptyList() else listOf("--override-alias", override)
        return start(Operation(Kind.Install, override, ref, emptyList(), true, custom = true)) {
            installing(override, args)
        }
    }

    fun remove(alias: String, displayName: String): Boolean =
        start(Operation(Kind.Remove, alias, displayName, emptyList(), true)) {
            val managedRan = alias in managed.running.value
            if (managedRan) {
                append("Stopping the $displayName container…")
                managed.stop(alias)
                if (alias in managed.running.value) {
                    _operation.update { it?.copy(failed = true) }
                    append("Couldn't stop the $displayName container; removal cancelled.")
                    return@start
                }
            }
            if (alias in sessions.running.value && (!managedRan || sessions.isOpen(alias))) {
                append("Stopping the $displayName session…")
                sessions.end(alias)
                val stopped = withTimeoutOrNull(endTimeoutMs) { sessions.running.first { alias !in it } }
                if (stopped == null) {
                    _operation.update { it?.copy(failed = true) }
                    append("Couldn't stop the $displayName session; removal cancelled.")
                    return@start
                }
            }
            execute(listOf("remove", alias))
        }

    fun test(alias: String, displayName: String): Boolean =
        start(Operation(Kind.Test, alias, displayName, emptyList(), true)) {
            execute(listOf("test", alias))
        }

    fun cancel() {
        synchronized(lock) {
            if (_operation.value?.running == true) job?.cancel()
        }
    }

    fun dismiss(): Boolean = synchronized(lock) {
        if (_operation.value?.running == true) return false
        _operation.value = null
        true
    }

    private fun post(operation: Operation): Boolean = synchronized(lock) {
        if (_operation.value?.running == true) return false
        _operation.value = operation
        true
    }

    private fun start(operation: Operation, work: suspend () -> Unit): Boolean = synchronized(lock) {
        val first = "${operation.kind.label} ${operation.displayName}…"
        if (!post(operation.copy(lines = listOf(first)))) return false
        task = sessions.beginTask(first) { cancel() }
        job = scope.launch { work() }.apply { invokeOnCompletion(::finish) }
        true
    }

    private fun finish(cause: Throwable?) {
        val ended = synchronized(lock) { task.also { task = null } }
        _operation.update {
            val cancelled = cause is CancellationException && it?.exitCode == null
            it?.copy(
                lines = if (cancelled) it.lines + "Cancelled." else it.lines,
                running = false,
                cancelled = cancelled,
                failed = it.failed && !cancelled,
            )
        }
        ended?.let(sessions::endTask)
    }

    private suspend fun installing(alias: String, args: List<String>) {
        val isNew = alias.isNotEmpty() && !isInstalled(alias)
        val before = if (alias.isEmpty()) unfinishedNames() else emptySet()
        try {
            execute(args)
        } catch (e: CancellationException) {
            withContext(NonCancellable) {
                if (alias.isEmpty()) {
                    (unfinishedNames() - before).forEach { cleanUp(listOf("remove", it)) }
                } else if (isNew && isUnfinished(alias)) {
                    cleanUp(listOf("remove", alias))
                }
            }
            throw e
        }
    }

    private suspend fun cleanUp(args: List<String>) {
        try {
            val code = command.run(args, ::append)
            if (code != 0) append("Exit code: $code")
        } catch (e: Exception) {
            append("ERROR: ${e.message}")
        }
    }

    private suspend fun execute(args: List<String>) {
        try {
            val code = command.run(args, ::append)
            _operation.update { it?.copy(exitCode = code, failed = code != 0) }
            append(if (code != 0) "Exit code: $code" else "Done.")
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            currentCoroutineContext().ensureActive()
            _operation.update { it?.copy(failed = true) }
            append("ERROR: ${e.message}")
        }
    }

    private fun append(line: String) {
        _operation.update { it?.copy(lines = it.lines + line) }
    }

    companion object {
        fun isValidOverrideAlias(alias: String): Boolean {
            if (alias.isEmpty() || alias.endsWith(".sh")) return false
            if (alias.contains('/') || alias.contains('\\') || alias.contains("..")) return false
            if (!alias.first().isAsciiLetterOrDigit()) return false
            return alias.all { it.isAsciiLetterOrDigit() || it == '_' || it == '.' || it == '+' || it == '-' }
        }

        private fun Char.isAsciiLetterOrDigit(): Boolean = this in 'a'..'z' || this in 'A'..'Z' || this in '0'..'9'
    }
}
