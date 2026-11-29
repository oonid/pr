package id.or.oo.pr.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CopyOnWriteArrayList

class ManagedSessionTest {

    private val pty = FakePty()
    private val output = StringBuffer()
    private val ended = CopyOnWriteArrayList<ManagedSession>()

    private fun session(
        endGraceMs: Long = 100,
        signalWaitMs: Long = 100,
        sink: (ByteArray, Int, Int) -> Unit = { buf, off, len -> output.append(String(buf, off, len)) },
    ) = ManagedSession(
        alias = "alpine",
        pty = pty,
        emulator = null,
        output = sink,
        onEnded = { ended += it },
        endGraceMs = endGraceMs,
        signalWaitMs = signalWaitMs,
        exitCodeWaitMs = 100,
    ).also { it.start() }

    @Test
    fun drainsOutputWithNoScreenAttached() {
        val s = session()
        pty.emit("hello ")
        pty.emit("world")
        eventually { output.toString() == "hello world" }
        assertFalse(s.hasScreen)
    }

    @Test
    fun anOutputFailureDropsThatChunkAndKeepsTheSessionReading() {
        var failNext = true
        val s = session(sink = { buf, off, len ->
            if (failNext) {
                failNext = false
                throw IllegalStateException("emulator failed")
            }
            output.append(String(buf, off, len))
        })
        pty.emit("lost")
        eventually { !failNext }
        pty.emit("kept")
        eventually { output.toString() == "kept" }
        assertNull(s.exit.value)
        assertTrue(ended.isEmpty())
    }

    @Test
    fun programExitRecordsTheCodeAndClosesThePty() {
        val s = session()
        pty.exit(3)
        eventually { ended.isNotEmpty() }
        assertEquals(ManagedSession.Exit(3), s.exit.value)
        assertTrue(pty.closed)
        assertSame(s, ended.single())
        assertFalse(s.endRequested)
    }

    @Test
    fun aReaderFailureWithNoExitCodeKillsTheShellBeforeClosing() {
        session()
        pty.failRead()
        eventually { ended.isNotEmpty() }
        assertEquals(listOf("kill", "close"), pty.calls)
    }

    @Test
    fun aReaderFailureForceKillsWhenTheKillDoesNotEndIt() {
        pty.ignoresKill = true
        session()
        pty.failRead()
        eventually { ended.isNotEmpty() }
        assertEquals(listOf("kill", "forceKill", "close"), pty.calls)
    }

    @Test
    fun aProgramExitDoesNotForceKill() {
        session()
        pty.exit(0)
        eventually { ended.isNotEmpty() }
        assertEquals(listOf("close"), pty.calls)
    }

    @Test
    fun endSendsEofAndMarksTheEndRequested() {
        val s = session(endGraceMs = 1_000)
        s.end()
        eventually { s.exit.value != null }
        assertTrue(pty.eofSent)
        assertFalse(pty.killed)
        assertTrue(s.endRequested)
    }

    @Test
    fun endKillsTheProgramWhenItIgnoresEof() {
        pty.ignoresEof = true
        val s = session()
        s.end()
        eventually { s.exit.value != null }
        assertTrue(pty.killed)
        assertFalse(pty.forceKilled)
        assertEquals(ManagedSession.Exit(137), s.exit.value)
    }

    @Test
    fun endForceKillsWhenTheKillDoesNotEndIt() {
        pty.ignoresEof = true
        pty.ignoresKill = true
        val s = session()
        s.end()
        eventually { s.exit.value != null }
        assertTrue(pty.forceKilled)
    }

    @Test
    fun endSignalsThenWaitsThenSendsEofThenKills() {
        pty.signalled = setOf(42)
        pty.ignoresEof = true
        pty.ignoresKill = true
        val s = session(endGraceMs = 1_000, signalWaitMs = 300)
        s.end()
        eventually(timeoutMs = 10_000) { s.exit.value != null }
        assertEquals(listOf("signal", "eof", "kill", "forceKill", "close"), pty.calls)
        assertTrue(pty.msBetween("signal", "eof") >= 300)
        assertTrue(pty.aliveQueries.isNotEmpty())
        assertTrue(pty.aliveQueries.all { it == setOf(42) })
    }

    @Test
    fun endSendsEofOnceTheSignalledProgramsHaveExited() {
        pty.signalled = setOf(42)
        pty.signalledExitAfterMs = 200
        val s = session(endGraceMs = 2_000, signalWaitMs = 3_000)
        s.end()
        eventually { s.exit.value != null }
        assertEquals(listOf("signal", "eof", "close"), pty.calls)
        assertTrue(pty.msBetween("signal", "eof") >= 150)
        assertTrue(pty.msBetween("signal", "eof") < 1_500)
    }

    @Test
    fun theSlowestEndFinishesWithinTheDerivedWorstCase() {
        pty.signalled = setOf(42)
        pty.ignoresEof = true
        pty.ignoresKill = true
        pty.forceKillLeavesNoExitCode = true
        pty.forceKillTakesMs = ProcessRunner.QUIT_WAIT_MS
        val s = ManagedSession(
            alias = "alpine",
            pty = pty,
            emulator = null,
            output = { _, _, _ -> },
            onEnded = { ended += it },
            endGraceMs = 1_000,
            signalWaitMs = 1_000,
            exitCodeWaitMs = 1_000,
            killExitWaitMs = 1_000,
        ).also { it.start() }
        val worstWithoutMargin = ManagedSession.endWorstCaseMs(
            signalWaitMs = 1_000,
            endGraceMs = 1_000,
            exitCodeWaitMs = 1_000,
            killExitWaitMs = 1_000,
        ) - ManagedSession.SCAN_MARGIN_MS
        val started = System.nanoTime()
        s.end()
        eventually(timeoutMs = 15_000) { s.exit.value != null }
        val tookMs = (System.nanoTime() - started) / 1_000_000
        assertEquals(listOf("signal", "eof", "kill", "forceKill", "kill", "forceKill", "close"), pty.calls)
        val worst = ManagedSession.endWorstCaseMs(
            signalWaitMs = 1_000,
            endGraceMs = 1_000,
            exitCodeWaitMs = 1_000,
            killExitWaitMs = 1_000,
        )
        assertTrue("took $tookMs ms", tookMs >= worstWithoutMargin && tookMs < worst)
    }

    @Test
    fun endFinishesWhenProotIsGoneButTheTerminalIsHeld() {
        pty.exitCode = 9
        pty.terminalHeld = true
        pty.ignoresEof = true
        pty.ignoresKill = true
        pty.survivors = setOf(1900)
        val s = session()
        s.end()
        eventually { s.exit.value != null }
        assertEquals(ManagedSession.Exit(9), s.exit.value)
        assertEquals(listOf("signal", "eof", "kill", "forceKill", "killSurvivors", "close"), pty.calls)
        assertSame(s, ended.single())
    }

    @Test
    fun endFinishesWhenProotIsGoneAndAWriteIsParked() {
        pty.exitCode = 9
        pty.terminalHeld = true
        pty.ignoresEof = true
        pty.ignoresKill = true
        pty.writeGate = java.util.concurrent.CountDownLatch(1)
        val s = session()
        s.write("stuck".toByteArray())
        eventually { pty.writesStarted == 1 }
        s.end()
        eventually { s.exit.value != null }
        assertEquals(ManagedSession.Exit(9), s.exit.value)
        assertEquals(listOf("signal", "eof", "kill", "forceKill", "killSurvivors", "close"), pty.calls)
        pty.writeGate?.countDown()
    }

    @Test
    fun endLeavesTheSurvivorsAloneWhileProotRuns() {
        pty.ignoresEof = true
        pty.ignoresKill = true
        pty.forceKillLeavesNoExitCode = true
        pty.forceKillTakesMs = 300
        val s = session()
        s.end()
        eventually { s.exit.value != null }
        Thread.sleep(300)
        assertFalse("killSurvivors" in pty.calls)
        assertEquals(1, pty.calls.count { it == "close" })
    }

    @Test
    fun theSlowestSurvivorSweepFinishesWithinTheDerivedWorstCase() {
        pty.signalled = setOf(42)
        pty.terminalHeld = true
        pty.ignoresEof = true
        pty.ignoresKill = true
        pty.forceKillTakesMs = ProcessRunner.QUIT_WAIT_MS
        val s = ManagedSession(
            alias = "alpine",
            pty = pty,
            emulator = null,
            output = { _, _, _ -> },
            onEnded = { ended += it },
            endGraceMs = 2_000,
            signalWaitMs = 100,
            exitCodeWaitMs = 10,
            killExitWaitMs = 10,
        ).also { it.start() }
        val worst = ManagedSession.endWorstCaseMs(
            signalWaitMs = 100,
            endGraceMs = 2_000,
            exitCodeWaitMs = 10,
            killExitWaitMs = 10,
        )
        val started = System.nanoTime()
        s.end()
        eventually(timeoutMs = 15_000) { s.exit.value != null }
        val tookMs = (System.nanoTime() - started) / 1_000_000
        assertEquals(listOf("signal", "eof", "kill", "forceKill", "killSurvivors", "close"), pty.calls)
        assertTrue("took $tookMs ms", tookMs >= worst - ManagedSession.SCAN_MARGIN_MS && tookMs < worst)
    }

    @Test
    fun endSendsEofAtOnceWhenNothingWasSignalled() {
        val s = session(endGraceMs = 2_000, signalWaitMs = 3_000)
        s.end()
        eventually { s.exit.value != null }
        assertEquals(listOf("signal", "eof", "close"), pty.calls)
        assertTrue(pty.msBetween("signal", "eof") < 500)
        assertTrue(pty.aliveQueries.isEmpty())
    }

    @Test
    fun aBlockedEofDoesNotDelayTheKill() {
        pty.eofBlocksUntilExit = true
        val s = session(endGraceMs = 1_000)
        s.end()
        eventually { s.exit.value != null }
        assertEquals(listOf("signal", "eof", "kill", "close"), pty.calls)
        assertEquals(ManagedSession.Exit(137), s.exit.value)
    }

    @Test
    fun endStopsWhenTheSignalEndsTheSession() {
        pty.signalled = setOf(42)
        pty.exitsOnSignal = true
        val s = session(endGraceMs = 2_000, signalWaitMs = 2_000)
        s.end()
        eventually { s.exit.value != null }
        Thread.sleep(300)
        assertEquals(listOf("signal", "close"), pty.calls)
        assertEquals(ManagedSession.Exit(129), s.exit.value)
    }

    @Test
    fun endStopsWhenTheEofEndsTheSession() {
        pty.signalled = setOf(42)
        pty.signalledExitAfterMs = 0
        val s = session(endGraceMs = 2_000)
        s.end()
        eventually { s.exit.value != null }
        Thread.sleep(300)
        assertEquals(listOf("signal", "eof", "close"), pty.calls)
    }

    @Test
    fun inputAndResizeAfterExitAreIgnored() {
        val s = session()
        pty.exit(0)
        eventually { s.exit.value != null }
        s.write("ls\n".toByteArray())
        s.resize(30, 90)
        assertTrue(pty.written.isEmpty())
        assertTrue(pty.resizes.isEmpty())
    }

    @Test
    fun inputAndResizeReachThePtyWhileRunning() {
        val s = session()
        s.write("ls\n".toByteArray())
        s.resize(30, 90)
        eventually { pty.written.toList() == listOf("ls\n") }
        assertEquals(listOf(30 to 90), pty.resizes)
    }

    private fun returnsQuickly(action: () -> Unit) {
        val done = java.util.concurrent.CountDownLatch(1)
        kotlin.concurrent.thread(isDaemon = true) {
            action()
            done.countDown()
        }
        assertTrue("blocked", done.await(500, java.util.concurrent.TimeUnit.MILLISECONDS))
    }

    @Test
    fun inputDoesNotWaitForAProgramThatIsNotReading() {
        pty.writeGate = java.util.concurrent.CountDownLatch(1)
        val s = session()

        returnsQuickly { s.write("a large paste".toByteArray()) }
        returnsQuickly { s.write("more".toByteArray()) }
        returnsQuickly { s.resize(10, 20) }

        assertEquals(listOf(10 to 20), pty.resizes)
        pty.writeGate?.countDown()
        eventually { pty.written.toList() == listOf("a large paste", "more") }
    }

    @Test
    fun inputKeepsItsOrder() {
        val s = session()
        val keys = (1..200).map { "k$it" }
        keys.forEach { s.write(it.toByteArray()) }
        eventually { pty.written.size == keys.size }
        assertEquals(keys, pty.written.toList())
    }

    @Test
    fun theCallersBufferCanBeReusedAfterWrite() {
        val s = session()
        val buffer = "abc".toByteArray()
        pty.writeGate = java.util.concurrent.CountDownLatch(1)
        returnsQuickly { s.write(buffer) }
        buffer[0] = 'x'.code.toByte()
        pty.writeGate?.countDown()
        eventually { pty.written.isNotEmpty() }
        assertEquals("abc", pty.written.single())
    }

    @Test
    fun aSessionWithInputStuckInTheProgramStillEnds() {
        pty.writeGate = java.util.concurrent.CountDownLatch(1)
        val s = session()
        returnsQuickly { s.write("stuck".toByteArray()) }

        s.end()

        eventually { ended.isNotEmpty() }
        assertTrue(pty.closed)
    }

    @Test
    fun attachReturnsTheScreenItReplaces() {
        val s = session()
        val first = ManagedSession.Screen {}
        val second = ManagedSession.Screen {}
        assertNull(s.attach(first))
        assertSame(first, s.attach(second))
        assertNull(s.attach(second))
        assertTrue(s.hasScreen)
    }

    @Test
    fun detachOnlyRemovesTheAttachedScreen() {
        val s = session()
        val first = ManagedSession.Screen {}
        val second = ManagedSession.Screen {}
        s.attach(first)
        s.attach(second)
        s.detach(first)
        assertTrue(s.hasScreen)
        s.detach(second)
        assertFalse(s.hasScreen)
    }

    @Test
    fun visibilityFollowsTheAttachedScreenOnly() {
        val s = session()
        val first = ManagedSession.Screen {}
        val second = ManagedSession.Screen {}
        assertFalse(s.screenVisible)
        s.attach(first)
        assertTrue(s.screenVisible)
        s.setVisible(first, false)
        assertFalse(s.screenVisible)
        s.attach(second)
        assertTrue(s.screenVisible)
        s.setVisible(first, false)
        assertTrue(s.screenVisible)
        s.detach(second)
        assertFalse(s.screenVisible)
    }

    @Test
    fun anOutputThatAlwaysFailsStillEndsWhenTheProgramExits() {
        val s = session(sink = { _, _, _ -> throw IllegalStateException("boom") })
        pty.emit("x")
        pty.emit("y")
        pty.exit(3)
        eventually { ended.isNotEmpty() }
        assertEquals(ManagedSession.Exit(3), s.exit.value)
        assertTrue(pty.closed)
    }

    @Test
    fun endTwiceSendsEofOnce() {
        pty.ignoresEof = true
        val s = session(endGraceMs = 1_000)
        s.end()
        s.end()
        eventually { s.exit.value != null }
        assertEquals(1, pty.eofCount)
    }

    @Test
    fun noInputReachesThePtyOnceItIsClosed() {
        val s = session()
        pty.onClose = {
            s.write("late".toByteArray())
            s.resize(1, 1)
            s.end()
        }
        pty.exit(0)
        eventually { ended.isNotEmpty() }
        assertEquals(0, pty.writesAfterClose)
        assertEquals(0, pty.resizesAfterClose)
        assertEquals(0, pty.eofCount)
    }

    @Test
    fun theDefaultEndTimeoutIsTheEndTimeoutOfTheDefaultSignalWait() {
        assertEquals(ManagedSession.END_TIMEOUT_MS, ManagedSession.endTimeoutMs())
        assertEquals(ManagedSession.END_TIMEOUT_MS, ManagedSession.endTimeoutMs(ManagedSession.SIGNAL_WAIT_MS))
    }

    @Test
    fun theEndTimeoutAddsTheHeadroomToTheWorstCaseOfItsSignalWait() {
        assertEquals(
            ManagedSession.endWorstCaseMs(65_000) + ManagedSession.TIMEOUT_HEADROOM_MS,
            ManagedSession.endTimeoutMs(65_000),
        )
    }
}
