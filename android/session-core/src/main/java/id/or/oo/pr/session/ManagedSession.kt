package id.or.oo.pr.session

import android.util.Log
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import org.connectbot.terminal.TerminalEmulator
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.locks.ReentrantReadWriteLock
import kotlin.concurrent.read
import kotlin.concurrent.thread

class ManagedSession(
    val alias: String,
    private val pty: Pty,
    val emulator: TerminalEmulator?,
    private val output: (ByteArray, Int, Int) -> Unit,
    private val onEnded: (ManagedSession) -> Unit,
    private val endGraceMs: Long = END_GRACE_MS,
    private val signalWaitMs: Long = SIGNAL_WAIT_MS,
    private val exitCodeWaitMs: Long = EXIT_CODE_WAIT_MS,
    private val killExitWaitMs: Long = KILL_EXIT_WAIT_MS,
) {
    fun interface Screen {
        fun close()
    }

    data class Exit(val code: Int?)

    private val _exit = MutableStateFlow<Exit?>(null)
    val exit: StateFlow<Exit?> = _exit

    private val endFlag = AtomicBoolean(false)
    val endRequested: Boolean
        get() = endFlag.get()

    @Volatile
    internal var onEndRequested: () -> Unit = {}

    private val ptyLock = ReentrantReadWriteLock()
    private val closing = AtomicBoolean(false)
    @Volatile
    private var closed = false
    private val input = LinkedBlockingQueue<ByteArray>()
    private val ended = CountDownLatch(1)
    private val screenLock = Any()
    private var screen: Screen? = null
    private var visible = false

    val hasScreen: Boolean
        get() = synchronized(screenLock) { screen != null }

    val screenVisible: Boolean
        get() = synchronized(screenLock) { screen != null && visible }

    fun setVisible(screen: Screen, visible: Boolean) {
        synchronized(screenLock) {
            if (this.screen === screen) this.visible = visible
        }
    }

    fun start() {
        thread(isDaemon = true, name = "pty-reader-$alias") { readLoop() }
        thread(isDaemon = true, name = "pty-writer-$alias") { writeLoop() }
    }

    fun write(data: ByteArray) {
        if (!closed) input.put(data.copyOf())
    }

    fun resize(rows: Int, cols: Int) {
        ptyLock.read { if (!closed) pty.resize(rows, cols) }
    }

    fun attach(screen: Screen): Screen? = synchronized(screenLock) {
        val previous = this.screen
        this.screen = screen
        visible = true
        previous?.takeIf { it !== screen }
    }

    fun detach(screen: Screen) {
        synchronized(screenLock) {
            if (this.screen === screen) this.screen = null
        }
    }

    fun end() {
        if (_exit.value != null) return
        if (!endFlag.compareAndSet(false, true)) return
        onEndRequested()
        thread(isDaemon = true, name = "pty-end-$alias") {
            val signalled = pty.signalTracees()
            if (signalled.isNotEmpty() && awaitEndOrExit(signalled)) return@thread
            thread(isDaemon = true, name = "pty-eof-$alias") { ptyLock.read { if (!closed) pty.sendEof() } }
            if (ended.await(endGraceMs, TimeUnit.MILLISECONDS)) return@thread
            pty.kill()
            if (ended.await(endGraceMs, TimeUnit.MILLISECONDS)) return@thread
            pty.forceKill()
            if (ended.await(endGraceMs, TimeUnit.MILLISECONDS)) return@thread
            if (pty.exitCode == null) return@thread
            pty.killSurvivors()
            closePty()
        }
    }

    private fun awaitEndOrExit(pids: Set<Int>): Boolean {
        val deadline = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(signalWaitMs)
        while (true) {
            val left = deadline - System.nanoTime()
            if (left <= 0) return false
            if (ended.await(minOf(left, TimeUnit.MILLISECONDS.toNanos(POLL_MS)), TimeUnit.NANOSECONDS)) return true
            if (!pty.alive(pids)) return ended.count == 0L
        }
    }

    private fun readLoop() {
        val buf = ByteArray(8192)
        var outputFailed = false
        try {
            while (true) {
                val n = pty.read(buf)
                if (n < 0) break
                if (n == 0) continue
                try {
                    output(buf, 0, n)
                } catch (e: Exception) {
                    if (!outputFailed) Log.w(TAG, "the output of $alias failed; its output is dropped while it fails", e)
                    outputFailed = true
                }
            }
        } catch (e: Exception) {
            Log.w(TAG, "reading $alias failed; ending the session", e)
        } finally {
            finish()
        }
    }

    private fun writeLoop() {
        try {
            while (true) {
                val data = input.take()
                if (data === STOP) return
                ptyLock.read { if (!closed) pty.write(data) }
            }
        } catch (e: Exception) {
        }
    }

    private fun awaitExitCode(ms: Long): Boolean {
        val deadline = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(ms)
        while (pty.exitCode == null && deadline - System.nanoTime() > 0) Thread.sleep(20)
        return pty.exitCode != null
    }

    private fun finish() {
        runCatching {
            if (!awaitExitCode(exitCodeWaitMs)) {
                pty.kill()
                if (!awaitExitCode(killExitWaitMs)) pty.forceKill()
            }
        }
        closePty()
        input.clear()
        input.put(STOP)
        _exit.value = Exit(pty.exitCode)
        ended.countDown()
        onEnded(this)
    }

    private fun closePty() {
        if (!closing.compareAndSet(false, true)) return
        closed = true
        runCatching { pty.close() }
        if (ptyLock.writeLock().tryLock(CLOSE_WAIT_MS, TimeUnit.MILLISECONDS)) ptyLock.writeLock().unlock()
    }

    companion object {
        const val END_GRACE_MS = 2_000L
        const val SIGNAL_WAIT_MS = 10_000L
        const val EXIT_CODE_WAIT_MS = 2_000L
        const val KILL_EXIT_WAIT_MS = 500L
        private const val POLL_MS = 50L
        private const val CLOSE_WAIT_MS = 500L
        private const val TAG = "PR"
        private val STOP = ByteArray(0)
        internal const val SCAN_MARGIN_MS = 1_000L
        internal const val TIMEOUT_HEADROOM_MS = 2_500L

        fun endWorstCaseMs(
            signalWaitMs: Long = SIGNAL_WAIT_MS,
            endGraceMs: Long = END_GRACE_MS,
            exitCodeWaitMs: Long = EXIT_CODE_WAIT_MS,
            killExitWaitMs: Long = KILL_EXIT_WAIT_MS,
        ): Long =
            signalWaitMs + endGraceMs + endGraceMs + ProcessRunner.QUIT_WAIT_MS +
                maxOf(exitCodeWaitMs + killExitWaitMs + ProcessRunner.QUIT_WAIT_MS, endGraceMs) + SCAN_MARGIN_MS

        fun endTimeoutMs(signalWaitMs: Long = SIGNAL_WAIT_MS): Long = endWorstCaseMs(signalWaitMs) + TIMEOUT_HEADROOM_MS

        val END_TIMEOUT_MS: Long = endTimeoutMs()
    }
}
