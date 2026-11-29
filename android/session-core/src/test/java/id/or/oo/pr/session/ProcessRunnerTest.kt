package id.or.oo.pr.session

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Test
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList

class ProcessRunnerTest {

    private val lines = CopyOnWriteArrayList<String>()

    private fun alive(pid: Int) = SystemProcFs.stat(pid)?.let(::processState).let { it != null && it != 'Z' && it != 'X' }

    private fun sh(script: String) = listOf("/bin/sh", "-c", script)

    private val myPid by lazy { File("/proc/self").canonicalFile.name.toInt() }

    @Before
    fun needsProc() {
        assumeTrue(File("/proc/self").exists())
    }

    private fun runner(stopWaitMs: Long = ProcessRunner.STOP_WAIT_MS) =
        ProcessRunner(
            myPid,
            { pid, signal -> ProcessBuilder("kill", "-$signal", "$pid").start().waitFor() },
            stopWaitMs = stopWaitMs,
        )

    private fun cancelAfterTwoLines(runner: ProcessRunner, script: String): Pair<List<Int>, Long> = runBlocking {
        var returned: Int? = null
        val job = launch(Dispatchers.Default) { returned = runner.run(sh(script), emptyMap()) { lines += it } }
        withTimeout(10_000) { while (lines.size < 2) delay(10) }
        val started = System.nanoTime()
        withTimeout(10_000) { job.cancelAndJoin() }
        assertTrue(job.isCancelled)
        assertNull(returned)
        lines.map { it.toInt() } to (System.nanoTime() - started) / 1_000_000
    }

    private fun cancelWithTree(
        script: String = "trap '' TERM; echo \$\$; exec sleep 30",
        onSignal: FakeProcFs.(pid: Int, signal: Int) -> Unit = { _, _ -> },
        tree: FakeProcFs.(root: Int) -> Unit,
    ): Pair<Int, List<Pair<Int, Int>>> = runBlocking {
        val sent = CopyOnWriteArrayList<Pair<Int, Int>>()
        val proc = FakeProcFs(childrenFiles = false)
        val runner = ProcessRunner(
            myPid,
            { pid, signal -> sent += pid to signal; proc.onSignal(pid, signal) },
            ProotProcesses(proc),
            stopWaitMs = 100,
        )
        val job = launch(Dispatchers.Default) { runner.run(sh(script), emptyMap()) { lines += it } }
        withTimeout(10_000) { while (lines.isEmpty()) delay(10) }
        val root = lines.first().toInt()
        proc.tree(root)
        withTimeout(10_000) { job.cancelAndJoin() }
        assertFalse(alive(root))
        root to sent.toList()
    }

    @Test
    fun linesStreamInOrderAndTheExitCodeIsReturned() = runBlocking {
        val code = withTimeout(10_000) {
            runner().run(sh("echo one; echo two >&2; exit 3"), emptyMap()) { lines += it }
        }
        assertEquals(listOf("one", "two"), lines)
        assertEquals(3, code)
    }

    @Test
    fun theEnvironmentIsPassed() = runBlocking {
        withTimeout(10_000) {
            runner().run(sh("echo \"\$PR_TEST_VALUE\""), mapOf("PR_TEST_VALUE" to "set")) { lines += it }
        }
        assertEquals(listOf("set"), lines)
    }

    @Test
    fun standardInputIsClosedSoAReaderOfItDoesNotBlock() = runBlocking {
        val code = withTimeout(10_000) {
            runner().run(sh("cat; echo done"), emptyMap()) { lines += it }
        }
        assertEquals(listOf("done"), lines)
        assertEquals(0, code)
    }

    @Test
    fun aFailingReadStopsTheProcessBeforeRethrowing() = runBlocking {
        var pid = 0
        val failure = runCatching {
            withTimeout(10_000) {
                runner(stopWaitMs = 500).run(sh("echo \$\$; exec sleep 30"), emptyMap()) {
                    pid = it.toInt()
                    throw IllegalStateException("boom")
                }
            }
        }.exceptionOrNull()
        assertEquals("boom", failure?.message)
        assertTrue(pid > 0)
        assertFalse(alive(pid))
    }

    @Test
    fun cancellingStopsTheProcessAndItsDescendants() {
        val (pids, tookMs) = cancelAfterTwoLines(runner(), "sleep 30 & echo \$!; echo \$\$; wait")
        assertTrue(pids.none(::alive))
        assertTrue("took $tookMs ms", tookMs < ProcessRunner.STOP_WAIT_MS)
    }

    @Test
    fun aTreeThatIgnoresTermIsKilledAfterTheWait() {
        val (pids, tookMs) = cancelAfterTwoLines(runner(stopWaitMs = 300), "trap '' TERM; sleep 30 & echo \$!; echo \$\$; wait")
        assertTrue(pids.none(::alive))
        assertTrue("took $tookMs ms", tookMs >= 300)
    }

    @Test
    fun aCommandThatExecsIntoAProgramIgnoringTermIsKilledThroughTheSignal() {
        val sent = CopyOnWriteArrayList<Pair<Int, Int>>()
        val recording = ProcessRunner(
            myPid,
            { pid, signal -> sent += pid to signal; ProcessBuilder("kill", "-$signal", "$pid").start().waitFor() },
            stopWaitMs = 300,
        )
        val (pids, _) = cancelAfterTwoLines(recording, "trap '' TERM; echo \$\$; echo \$\$; exec sleep 30")
        val root = pids.first()
        assertTrue(sent.toString(), root to 9 in sent)
        assertFalse(alive(root))
    }

    @Test
    fun aPidIsReadFromAnAndroidProcessDescription() {
        assertEquals(1234, ProcessRunner.pidIn("Process[pid=1234, hasExited=false, exitcode=0]"))
        assertNull(ProcessRunner.pidIn("Process[hasExited=false]"))
    }

    @Test
    fun anExitCodeKnownWhenCancellationArrivesIsReturned() = runBlocking {
        var result: Int? = null
        val job = launch { result = runner().run(sh("echo started; sleep 0.3; exit 7"), emptyMap()) { lines += it } }
        withTimeout(10_000) { while (lines.isEmpty()) delay(5) }
        delay(20)
        Thread.sleep(1_000)

        job.cancel()
        job.join()

        assertEquals(7, result)
    }

    @Test
    fun anExitThatHappenedBeforeTheCancelIsReturnedWhileADescendantHoldsTheOutput() = runBlocking {
        var result: Int? = null
        val job = launch(Dispatchers.Default) {
            result = runner().run(sh("(sleep 1.5; echo late) & echo \$\$; exit 0"), emptyMap()) { lines += it }
        }
        withTimeout(10_000) { while (lines.isEmpty()) delay(5) }
        val shell = lines.first().toInt()
        withTimeout(10_000) { while (SystemProcFs.stat(shell) != null) delay(5) }

        withTimeout(10_000) { job.cancelAndJoin() }

        assertEquals(0, result)
    }

    @Test
    fun cancelReachesATraceeReparentedToInit() {
        val (root, sent) = cancelWithTree { root ->
            add(root, ppid = myPid)
            add(200, ppid = root)
            add(300, ppid = 1, tracer = 200)
            add(900, ppid = myPid)
            add(901, ppid = 1, tracer = 900)
        }
        assertEquals(listOf(root to 15, 300 to 15, 200 to 15, 200 to 3, 300 to 9, 200 to 9, root to 9), sent)
    }

    @Test
    fun cancelOfALoginRootedAtProotQuitsItFirst() {
        val (root, sent) = cancelWithTree { root ->
            add(root, ppid = myPid)
            add(300, ppid = 1, tracer = root)
        }
        assertEquals(listOf(300 to 15, root to 15, root to 3, 300 to 9, root to 9), sent)
    }

    @Test
    fun aCancelAfterTheProcessExitedSignalsNothing() = runBlocking {
        val sent = CopyOnWriteArrayList<Pair<Int, Int>>()
        val runner = ProcessRunner(myPid, { pid, signal -> sent += pid to signal })
        var result: Int? = null
        val job = launch(Dispatchers.Default) {
            result = runner.run(sh("(sleep 3; echo late) & echo \$\$; exit 5"), emptyMap()) { lines += it }
        }
        withTimeout(10_000) { while (lines.isEmpty()) delay(5) }
        val shell = lines.first().toInt()
        withTimeout(10_000) { while (SystemProcFs.stat(shell) != null) delay(5) }
        val started = System.nanoTime()

        withTimeout(10_000) { job.cancelAndJoin() }

        val tookMs = (System.nanoTime() - started) / 1_000_000
        assertEquals(emptyList<Pair<Int, Int>>(), sent.toList())
        assertEquals(5, result)
        assertTrue("took $tookMs ms", tookMs < 1_000)
    }

    @Test
    fun aReusedPidOfAnExitedTraceeHasItsChildrenSpared() {
        val (root, sent) = cancelWithTree(
            onSignal = { pid, signal ->
                if (pid == 200 && signal == 3) {
                    add(300, ppid = 1)
                    add(310, ppid = 300)
                    add(311, ppid = 1, tracer = 300)
                }
            },
        ) { root ->
            add(root, ppid = myPid)
            add(200, ppid = root)
            add(300, ppid = 1, tracer = 200)
        }
        assertEquals(listOf(root to 15, 300 to 15, 200 to 15, 200 to 3, 300 to 9, 200 to 9, root to 9), sent)
    }

    @Test
    fun aProotThatExitsOnQuitIsNotKilled() {
        var prCli = 0
        val (root, sent) = cancelWithTree(
            onSignal = { pid, signal ->
                if (pid == 200 && signal == 3) {
                    add(300, ppid = 1, tracer = 200, state = 'Z')
                    add(200, ppid = prCli, state = 'Z')
                }
            },
        ) { root ->
            prCli = root
            add(root, ppid = myPid)
            add(200, ppid = root)
            add(300, ppid = 1, tracer = 200)
        }
        assertEquals(listOf(root to 15, 300 to 15, 200 to 15, 200 to 3, root to 9), sent)
    }

    @Test
    fun aTraceeThatAppearsAfterTheFirstScanIsKilled() {
        val (root, sent) = cancelWithTree(
            onSignal = { pid, signal -> if (pid == 200 && signal == 3) add(400, ppid = 1, tracer = 200) },
        ) { root ->
            add(root, ppid = myPid)
            add(200, ppid = root)
            add(300, ppid = 1, tracer = 200)
        }
        assertEquals(listOf(root to 15, 300 to 15, 200 to 15, 200 to 3, 300 to 9, 400 to 9, 200 to 9, root to 9), sent)
    }

    @Test
    fun aRootReapedDuringTheStopIsNotSignalledAgain() {
        val (root, sent) = cancelWithTree(script = "echo \$\$; exec sleep 30") { root ->
            add(root, ppid = myPid)
            add(200, ppid = root)
            add(300, ppid = 1, tracer = 200)
        }
        assertEquals(listOf(root to 15, 300 to 15, 200 to 15, 200 to 3, 300 to 9, 200 to 9), sent)
    }
}
