package id.or.oo.pr.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

class SessionManagerTest {

    private val ptys = ConcurrentHashMap<String, FakePty>()
    private val created = AtomicInteger()
    private val foregroundCalls = CopyOnWriteArrayList<String>()
    private val endedNotices = CopyOnWriteArrayList<Pair<String, Int?>>()
    private var failNext = false
    private var foregroundFails = false
    private val runningAtStart = CopyOnWriteArrayList<List<String>>()
    @Volatile private var beforeEnded: (ManagedSession) -> Unit = {}
    @Volatile private var endGraceMs = 100L

    private val factory = SessionManager.SessionFactory { alias, onEnded ->
        if (failNext) throw IllegalStateException("pr-cli not found")
        created.incrementAndGet()
        val pty = FakePty()
        ptys[alias] = pty
        ManagedSession(
            alias,
            pty,
            null,
            { _, _, _ -> },
            { session -> beforeEnded(session); onEnded(session) },
            endGraceMs = endGraceMs,
            exitCodeWaitMs = 100,
        )
    }

    private val foreground: SessionManager.ForegroundController = object : SessionManager.ForegroundController {
        override fun start() {
            if (foregroundFails) throw IllegalStateException("not allowed")
            runningAtStart += manager.running.value
            foregroundCalls += "start"
        }
    }

    private val manager = SessionManager(factory, foreground) { alias, code -> endedNotices += alias to code }

    private fun open(alias: String) =
        (manager.open(alias) as SessionManager.OpenResult.Opened).session

    @Test
    fun aTaskWithNothingRunningStartsTheForegroundUntilItEnds() {
        val task = manager.beginTask("Installing alpine…") {}

        assertEquals(listOf("start"), foregroundCalls)
        assertEquals(listOf("Installing alpine…"), manager.tasks.value)
        manager.endTask(task)
        assertEquals(emptyList<String>(), manager.tasks.value)
    }

    @Test
    fun aTaskWhileASessionRunsDoesNotStartTheForegroundAgain() {
        open("alpine")
        manager.beginTask("Testing debian…") {}

        assertEquals(listOf("start"), foregroundCalls)
    }

    @Test
    fun aSessionOpenedWhileATaskRunsDoesNotStartTheForegroundAgain() {
        manager.beginTask("Installing debian…") {}
        open("alpine")

        assertEquals(listOf("start"), foregroundCalls)
    }

    @Test
    fun aTaskAfterTheLastOneEndedStartsTheForegroundAgain() {
        manager.endTask(manager.beginTask("Installing alpine…") {})
        manager.beginTask("Removing alpine…") {}

        assertEquals(listOf("start", "start"), foregroundCalls)
    }

    @Test
    fun endingATaskRemovesOnlyThatTaskAndOnlyOnce() {
        val first = manager.beginTask("Testing alpine…") {}
        manager.beginTask("Testing alpine…") {}

        manager.endTask(first)
        manager.endTask(first)

        assertEquals(listOf("Testing alpine…"), manager.tasks.value)
    }

    @Test
    fun cancelTasksCancelsEveryRunningTask() {
        val cancelled = CopyOnWriteArrayList<String>()
        manager.beginTask("Installing alpine…") { cancelled += "alpine" }
        manager.beginTask("Installing debian…") { cancelled += "debian" }

        manager.cancelTasks()

        assertEquals(listOf("alpine", "debian"), cancelled)
    }

    @Test
    fun aTaskWhoseForegroundStartFailsReportsTheError() {
        foregroundFails = true

        manager.beginTask("Installing alpine…") {}

        assertEquals("not allowed", manager.backgroundError.value)
    }

    @Test
    fun aSessionOpenedAfterATaskCouldNotStartTheForegroundTriesAgain() {
        foregroundFails = true
        manager.beginTask("Installing alpine…") {}
        foregroundFails = false

        open("alpine")

        assertEquals(listOf("start"), foregroundCalls)
        assertNull(manager.backgroundError.value)
    }

    @Test
    fun aTaskBegunAfterASessionCouldNotStartTheForegroundTriesAgain() {
        foregroundFails = true
        open("alpine")
        foregroundFails = false

        manager.beginTask("Installing debian…") {}

        assertEquals(listOf("start"), foregroundCalls)
        assertNull(manager.backgroundError.value)
    }

    @Test
    fun theBackgroundErrorClearsWhenTheLastTaskEnds() {
        foregroundFails = true
        val task = manager.beginTask("Installing alpine…") {}

        manager.endTask(task)

        assertNull(manager.backgroundError.value)
    }

    @Test
    fun retryingAfterAFailedStartStartsTheForegroundAgain() {
        foregroundFails = true
        open("alpine")
        foregroundFails = false

        manager.retryBackground()

        assertEquals(listOf("start"), foregroundCalls)
        assertNull(manager.backgroundError.value)
    }

    @Test
    fun retryingAfterAFailedStartForATaskStartsTheForegroundAgain() {
        foregroundFails = true
        manager.beginTask("Installing alpine…") {}
        foregroundFails = false

        manager.retryBackground()

        assertEquals(listOf("start"), foregroundCalls)
    }

    @Test
    fun retryingWhenTheForegroundIsRunningDoesNothing() {
        open("alpine")

        manager.retryBackground()

        assertEquals(listOf("start"), foregroundCalls)
    }

    @Test
    fun retryingWithNothingRunningDoesNothing() {
        manager.retryBackground()

        assertEquals(emptyList<String>(), foregroundCalls)
    }

    @Test
    fun aRetryThatFailsAgainKeepsTheNewError() {
        foregroundFails = true
        open("alpine")

        manager.retryBackground()

        assertEquals("not allowed", manager.backgroundError.value)
    }

    @Test
    fun settingKeepCpuAwakeWithNoSessionsLeavesItOff() {
        manager.setKeepCpuAwake(true)
        assertEquals(false, manager.keepCpuAwake.value)
    }

    @Test
    fun settingKeepCpuAwakeWhileRunningSetsIt() {
        open("alpine")
        manager.setKeepCpuAwake(true)
        assertEquals(true, manager.keepCpuAwake.value)
    }

    @Test
    fun openingARunningContainerReturnsTheSameSession() {
        val first = open("alpine")
        val second = open("alpine")
        assertSame(first, second)
        assertEquals(1, created.get())
        assertEquals(listOf("alpine"), manager.running.value)
    }

    @Test
    fun openingAnEndingSessionWaitsThenStartsAFreshOne() {
        val session = open("alpine")
        ptys.getValue("alpine").ignoresEof = true
        manager.end("alpine")
        assertEquals(SessionManager.OpenResult.Ending(session), manager.open("alpine"))
        eventually { session.exit.value != null }
        assertNotSame(session, open("alpine"))
        assertEquals(2, created.get())
    }

    @Test
    fun foregroundStartsWithTheFirstSessionOnly() {
        open("alpine")
        open("ubuntu")
        assertEquals(listOf("alpine", "ubuntu"), manager.running.value)
        assertEquals(listOf("start"), foregroundCalls)
        manager.end("alpine")
        eventually { manager.running.value == listOf("ubuntu") }
        ptys.getValue("ubuntu").exit(0)
        eventually { manager.running.value.isEmpty() }
        assertEquals(listOf("start"), foregroundCalls)
    }

    @Test
    fun keepCpuAwakeResetsWhenTheLastSessionEnds() {
        open("alpine")
        manager.setKeepCpuAwake(true)
        manager.endAll()
        eventually { manager.running.value.isEmpty() }
        assertEquals(false, manager.keepCpuAwake.value)
    }

    @Test
    fun programExitWithNoScreenPostsTheEndedNotice() {
        open("alpine")
        ptys.getValue("alpine").exit(1)
        eventually { endedNotices.isNotEmpty() }
        assertEquals(listOf("alpine" to 1), endedNotices)
    }

    @Test
    fun endingASessionPostsNoEndedNotice() {
        open("alpine")
        manager.end("alpine")
        eventually { manager.running.value.isEmpty() }
        Thread.sleep(50)
        assertTrue(endedNotices.isEmpty())
    }

    @Test
    fun anEndedSessionStaysWhileAScreenShowsIt() {
        val session = open("alpine")
        val screen = ManagedSession.Screen {}
        manager.attach(session, screen)
        ptys.getValue("alpine").exit(2)
        eventually { session.exit.value != null }
        eventually { manager.running.value.isEmpty() }
        assertTrue(endedNotices.isEmpty())
        manager.detach(session, screen)
        val next = open("alpine")
        assertNotSame(session, next)
        assertEquals(2, created.get())
    }

    @Test
    fun programExitWhileTheScreenIsHiddenPostsTheNotice() {
        val session = open("alpine")
        val screen = ManagedSession.Screen {}
        manager.attach(session, screen)
        manager.setVisible(session, screen, false)
        ptys.getValue("alpine").exit(3)
        eventually { endedNotices.isNotEmpty() }
        assertEquals(listOf("alpine" to 3), endedNotices)
        assertTrue(session.hasScreen)
    }

    @Test
    fun aScreenShownAgainBeforeTheExitPostsNoNotice() {
        val session = open("alpine")
        val screen = ManagedSession.Screen {}
        manager.attach(session, screen)
        manager.setVisible(session, screen, false)
        manager.setVisible(session, screen, true)
        ptys.getValue("alpine").exit(3)
        eventually { session.exit.value != null }
        eventually { manager.running.value.isEmpty() }
        Thread.sleep(50)
        assertTrue(endedNotices.isEmpty())
    }

    @Test
    fun endingWhileTheScreenIsHiddenPostsNoNotice() {
        val session = open("alpine")
        val screen = ManagedSession.Screen {}
        manager.attach(session, screen)
        manager.setVisible(session, screen, false)
        manager.end("alpine")
        eventually { manager.running.value.isEmpty() }
        Thread.sleep(50)
        assertTrue(endedNotices.isEmpty())
    }

    @Test
    fun isOpenTellsWhetherOpenWouldReturnAnExistingSession() {
        assertFalse(manager.isOpen("alpine"))
        assertEquals(0, created.get())

        val session = open("alpine")
        assertTrue(manager.isOpen("alpine"))

        val screen = ManagedSession.Screen {}
        manager.attach(session, screen)
        ptys.getValue("alpine").exit(2)
        eventually { session.exit.value != null }
        manager.detach(session, screen, retainEnded = true)
        assertTrue(manager.isOpen("alpine"))

        val recreated = ManagedSession.Screen {}
        manager.attach(session, recreated)
        manager.detach(session, recreated)
        assertFalse(manager.isOpen("alpine"))
        assertEquals(1, created.get())
    }

    @Test
    fun aRecreatedScreenGetsTheEndedSessionBack() {
        val session = open("alpine")
        val screen = ManagedSession.Screen {}
        manager.attach(session, screen)
        ptys.getValue("alpine").exit(2)
        eventually { session.exit.value != null }
        eventually { manager.running.value.isEmpty() }
        manager.detach(session, screen, retainEnded = true)
        assertSame(session, open("alpine"))
        val recreated = ManagedSession.Screen {}
        manager.attach(session, recreated)
        manager.detach(session, recreated)
        assertNotSame(session, open("alpine"))
        assertEquals(2, created.get())
    }

    @Test
    fun aRetainedEndedSessionIsReturnedUntilAScreenAttaches() {
        val session = open("alpine")
        val screen = ManagedSession.Screen {}
        manager.attach(session, screen)
        ptys.getValue("alpine").exit(2)
        eventually { session.exit.value != null }
        manager.detach(session, screen, retainEnded = true)
        assertSame(session, open("alpine"))
        assertSame(session, open("alpine"))
        val recreated = ManagedSession.Screen {}
        manager.attach(session, recreated)
        manager.detach(session, recreated)
        assertNotSame(session, open("alpine"))
    }

    @Test
    fun aRetainedSessionEndingBetweenOpenAndAttachIsKept() {
        val session = open("alpine")
        val screen = ManagedSession.Screen {}
        manager.attach(session, screen)
        manager.detach(session, screen, retainEnded = true)
        assertSame(session, open("alpine"))
        ptys.getValue("alpine").exit(4)
        eventually { session.exit.value != null }
        eventually { manager.running.value.isEmpty() }
        Thread.sleep(50)
        assertTrue(endedNotices.isEmpty())
        val recreated = ManagedSession.Screen {}
        manager.attach(session, recreated)
        manager.detach(session, recreated)
        assertNotSame(session, open("alpine"))
    }

    @Test
    fun aSessionEndingDuringRecreationIsKeptForTheNewScreen() {
        val session = open("alpine")
        val screen = ManagedSession.Screen {}
        manager.attach(session, screen)
        manager.detach(session, screen, retainEnded = true)
        ptys.getValue("alpine").exit(4)
        eventually { session.exit.value != null }
        eventually { manager.running.value.isEmpty() }
        Thread.sleep(50)
        assertTrue(endedNotices.isEmpty())
        assertSame(session, open("alpine"))
    }

    @Test
    fun attachingANewScreenClosesThePreviousOne() {
        val session = open("alpine")
        val closed = CountDownLatch(1)
        manager.attach(session, ManagedSession.Screen { closed.countDown() })
        manager.attach(session, ManagedSession.Screen {})
        assertEquals(0L, closed.count)
    }

    @Test
    fun aFailedStartIsReportedAndStartsNothing() {
        failNext = true
        val result = manager.open("alpine")
        assertEquals(SessionManager.OpenResult.Failed("pr-cli not found"), result)
        assertTrue(manager.running.value.isEmpty())
        assertTrue(foregroundCalls.isEmpty())
    }

    @Test
    fun aForegroundFailureIsReportedAndTheSessionStillOpens() {
        foregroundFails = true
        open("alpine")
        assertEquals(listOf("alpine"), manager.running.value)
        assertEquals("not allowed", manager.backgroundError.value)
    }

    @Test
    fun aStartedForegroundClearsTheBackgroundError() {
        foregroundFails = true
        open("alpine")
        assertEquals("not allowed", manager.backgroundError.value)
        manager.foregroundStarted()
        assertNull(manager.backgroundError.value)
    }

    @Test
    fun concurrentOpensCreateOneSession() {
        val start = CountDownLatch(1)
        val opened = CopyOnWriteArrayList<ManagedSession>()
        val threads = (1..8).map {
            thread {
                start.await()
                opened += open("alpine")
            }
        }
        start.countDown()
        threads.forEach { it.join() }
        assertEquals(1, created.get())
        assertEquals(1, opened.toSet().size)
    }

    @Test
    fun endAllEndsEverySession() {
        endGraceMs = 1_000
        open("alpine")
        open("ubuntu")
        manager.endAll()
        eventually { manager.running.value.isEmpty() }
        assertTrue(ptys.values.all { it.eofSent })
    }

    @Test
    fun backgroundErrorIsNullWhenTheServiceStarts() {
        open("alpine")
        assertNull(manager.backgroundError.value)
    }

    @Test
    fun theLastSessionEndingEmptiesRunningWithoutCallingTheForeground() {
        open("alpine")
        manager.setKeepCpuAwake(true)
        manager.endAll()
        eventually { manager.running.value.isEmpty() }
        assertEquals(false, manager.keepCpuAwake.value)
        assertEquals(listOf("start"), foregroundCalls)
    }

    @Test
    fun runningIsPublishedBeforeTheForegroundStarts() {
        open("alpine")
        assertEquals(listOf(listOf("alpine")), runningAtStart)
    }

    @Test
    fun aSessionAfterTheLastOneEndedStartsTheForegroundAgain() {
        open("alpine")
        ptys.getValue("alpine").exit(0)
        eventually { manager.running.value.isEmpty() }
        open("alpine")
        assertEquals(listOf("alpine"), manager.running.value)
        assertEquals(listOf("start", "start"), foregroundCalls)
    }

    @Test
    fun aStaleBackgroundErrorClearsWhenTheLastSessionEnds() {
        foregroundFails = true
        open("alpine")
        assertEquals("not allowed", manager.backgroundError.value)
        manager.end("alpine")
        eventually { manager.running.value.isEmpty() }
        eventually { manager.backgroundError.value == null }
    }

    @Test
    fun detachingAfterExitWithoutReopenDropsTheSession() {
        val session = open("alpine")
        val screen = ManagedSession.Screen {}
        manager.attach(session, screen)
        ptys.getValue("alpine").exit(0)
        eventually { manager.running.value.isEmpty() }
        manager.detach(session, screen)
        assertTrue(manager.running.value.isEmpty())
        assertNotSame(session, open("alpine"))
    }

    @Test
    fun detachingBetweenExitAndOnEndedStillClearsRunning() {
        val screen = ManagedSession.Screen {}
        beforeEnded = { session -> manager.detach(session, screen) }
        val session = open("alpine")
        manager.attach(session, screen)
        manager.setKeepCpuAwake(true)
        ptys.getValue("alpine").exit(0)
        eventually { session.exit.value != null }
        eventually { manager.running.value.isEmpty() }
        assertEquals(false, manager.keepCpuAwake.value)
    }

    @Test
    fun endListsTheSessionAsEndingUntilItExits() {
        endGraceMs = 5_000
        open("alpine")
        open("ubuntu")
        ptys.getValue("alpine").ignoresEof = true
        manager.end("alpine")
        assertEquals(listOf("alpine"), manager.ending.value)
        assertEquals(listOf("alpine", "ubuntu"), manager.running.value)
        ptys.getValue("alpine").exit(0)
        eventually { manager.running.value == listOf("ubuntu") && manager.ending.value.isEmpty() }
        ptys.getValue("ubuntu").exit(0)
    }

    @Test
    fun endAllListsEverySessionAsEnding() {
        endGraceMs = 5_000
        open("alpine")
        open("ubuntu")
        ptys.values.forEach { it.ignoresEof = true }
        manager.endAll()
        assertEquals(listOf("alpine", "ubuntu"), manager.ending.value)
        ptys.values.forEach { it.exit(0) }
        eventually { manager.running.value.isEmpty() && manager.ending.value.isEmpty() }
    }

    @Test
    fun endingTheSessionDirectlyListsItAsEnding() {
        endGraceMs = 5_000
        val session = open("alpine")
        ptys.getValue("alpine").ignoresEof = true
        session.end()
        assertEquals(listOf("alpine"), manager.ending.value)
        ptys.getValue("alpine").exit(0)
        eventually { manager.ending.value.isEmpty() }
    }

    @Test
    fun aSessionThatExitsOnItsOwnIsNeverListedAsEnding() {
        open("alpine")
        ptys.getValue("alpine").exit(0)
        eventually { manager.running.value.isEmpty() }
        assertTrue(manager.ending.value.isEmpty())
    }
    @Test
    fun managedContainersStartTheForegroundAndCountAsRunning() {
        manager.setManaged(listOf("web"))
        assertEquals(listOf("web"), manager.running.value)
        assertEquals(listOf("start"), foregroundCalls)
        manager.setManaged(emptyList())
        assertEquals(emptyList<String>(), manager.running.value)
    }

    @Test
    fun aSessionAndAManagedContainerOfOneNameCountOnce() {
        open("alpine")
        manager.setManaged(listOf("alpine", "web"))
        assertEquals(listOf("alpine", "web"), manager.running.value)
        assertEquals(listOf("start"), foregroundCalls)
    }

    @Test
    fun keepCpuAwakeResetsWhenTheLastManagedContainerEnds() {
        manager.setManaged(listOf("web"))
        manager.setKeepCpuAwake(true)
        assertEquals(true, manager.keepCpuAwake.value)
        manager.setManaged(emptyList())
        assertEquals(false, manager.keepCpuAwake.value)
    }

    @Test
    fun endAllAlsoEndsManagedContainers() {
        var ended = 0
        manager.onEndAll = { ended++ }
        manager.endAll()
        assertEquals(1, ended)
    }
}
