package id.or.oo.pr.session

import java.io.IOException
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue

class FakePty : Pty {
    private val chunks = LinkedBlockingQueue<ByteArray>()
    private val end = ByteArray(0)
    private val broken = ByteArray(0)

    val written = CopyOnWriteArrayList<String>()
    val resizes = CopyOnWriteArrayList<Pair<Int, Int>>()
    val calls = CopyOnWriteArrayList<String>()
    private val callTimes = ConcurrentHashMap<String, Long>()

    @Volatile var signalled: Set<Int> = emptySet()
    @Volatile var exitsOnSignal = false
    @Volatile var signalledExitAfterMs: Long? = null
    val aliveQueries = CopyOnWriteArrayList<Set<Int>>()
    @Volatile private var signalledAt = 0L

    @Volatile var ignoresEof = false
    @Volatile var eofBlocksUntilExit = false
    private val exited = CountDownLatch(1)
    @Volatile var ignoresKill = false
    @Volatile var forceKillLeavesNoExitCode = false
    @Volatile var forceKillTakesMs = 0L
    @Volatile var terminalHeld = false
    @Volatile var survivors: Set<Int> = emptySet()
    @Volatile var eofSent = false
    @Volatile var killed = false
    @Volatile var forceKilled = false
    @Volatile var closed = false
    @Volatile var eofCount = 0
    @Volatile var writesAfterClose = 0
    @Volatile var resizesAfterClose = 0
    @Volatile var onClose: () -> Unit = {}
    @Volatile var writeGate: CountDownLatch? = null
    @Volatile var writesStarted = 0

    @Volatile
    override var exitCode: Int? = null

    fun emit(text: String) = chunks.put(text.toByteArray())

    fun msBetween(first: String, second: String): Long =
        (callTimes.getValue(second) - callTimes.getValue(first)) / 1_000_000

    private fun record(call: String) {
        callTimes[call] = System.nanoTime()
        calls += call
    }

    fun failRead() = chunks.put(broken)

    fun exit(code: Int) {
        exitCode = code
        exited.countDown()
        writeGate?.countDown()
        chunks.put(end)
    }

    override fun read(buf: ByteArray): Int {
        val chunk = chunks.take()
        if (chunk === end) return -1
        if (chunk === broken) throw IOException("read failed")
        System.arraycopy(chunk, 0, buf, 0, chunk.size)
        return chunk.size
    }

    override fun write(data: ByteArray): Int {
        writesStarted++
        writeGate?.await()
        if (exitCode != null && writeGate != null) throw IOException("Input/output error")
        if (closed) writesAfterClose++
        written += String(data)
        return data.size
    }

    override fun resize(rows: Int, cols: Int) {
        if (closed) resizesAfterClose++
        resizes += rows to cols
    }

    override fun signalTracees(): Set<Int> {
        record("signal")
        signalledAt = System.nanoTime()
        if (exitsOnSignal) exit(129)
        return signalled
    }

    override fun alive(pids: Set<Int>): Boolean {
        aliveQueries += pids
        val exitAfter = signalledExitAfterMs ?: return true
        return (System.nanoTime() - signalledAt) / 1_000_000 < exitAfter
    }

    override fun sendEof() {
        record("eof")
        eofSent = true
        eofCount++
        if (eofBlocksUntilExit) exited.await() else if (!ignoresEof) exit(0)
    }

    override fun kill() {
        record("kill")
        killed = true
        if (!ignoresKill) exit(137)
    }

    override fun forceKill() {
        record("forceKill")
        forceKilled = true
        Thread.sleep(forceKillTakesMs)
        when {
            terminalHeld -> exitCode = exitCode ?: 137
            forceKillLeavesNoExitCode -> chunks.put(end)
            else -> exit(137)
        }
    }

    override fun killSurvivors(): Set<Int> {
        record("killSurvivors")
        return survivors
    }

    override fun close() {
        record("close")
        closed = true
        chunks.put(end)
        onClose()
    }
}
