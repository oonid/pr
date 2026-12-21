package id.or.oo.pr.session

import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class ReconcilerTest {

    @get:Rule
    val folder = TemporaryFolder()

    private val store by lazy { RuntimeStore(folder.newFolder("pr-runtime")) }
    private val proc = FakeProcFs(childrenFiles = true)
    private val uid = 10516
    private val self = ProcessIdentity(9000, 90000)
    private var boot: String? = "boot-a"
    private var exits = emptyList<ExitContext.AppExit>()
    private val now = 1797760000000L

    private val reconciler by lazy {
        Reconciler(store, proc, self, uid, bootId = { boot }, appExits = { exits }, clock = { now })
    }

    private val oldApp = ProcessIdentity(4300, 40000)

    private fun record(
        generation: Long = 1,
        observation: Observation = Observation.LIVE,
        app: ProcessIdentity = oldApp,
        tracer: ProcessIdentity? = ProcessIdentity(4330, 40010),
        main: ProcessIdentity? = ProcessIdentity(4350, 40020),
        bootId: String? = "boot-a",
        alias: String = "a1-nginx",
    ) = RuntimeRecord(
        alias = alias,
        instance = "%032x".format(generation),
        generation = generation,
        desired = Desired.RUN,
        observation = observation,
        outcome = if (observation == Observation.ENDED) Outcome.Exited(0, null) else null,
        bootId = bootId,
        uid = uid,
        app = app,
        tracer = tracer,
        main = main,
        requestedAt = 1797750000000L + generation,
        endedAt = if (observation == Observation.ENDED) 1797750000100L else null,
    )

    private fun interrupted(record: RuntimeRecord, context: ExitContext?) =
        record.copy(observation = Observation.ENDED, outcome = Outcome.Interrupted(context), endedAt = now)

    private fun stored(alias: String = "a1-nginx") = store.records(alias)

    @Test
    fun endedRunsAreLeftAlone() {
        val ended = record(observation = Observation.ENDED)
        store.write(ended)
        assertEquals(emptyList<Reconciled>(), reconciler.reconcile())
        assertEquals(listOf(ended), stored())
    }

    @Test
    fun aRunOfThisProcessIsLeftAlone() {
        val own = record(app = self)
        store.write(own)
        proc.add(4330, ppid = 9000, start = 40010, uid = uid)
        assertEquals(emptyList<Reconciled>(), reconciler.reconcile())
        assertEquals(listOf(own), stored())
    }

    @Test
    fun aRunFromAnotherBootWasInterruptedByTheReboot() {
        val old = record(bootId = "boot-b")
        store.write(old)
        proc.add(4330, ppid = 1, start = 40010, uid = uid)
        val expected = interrupted(old, ExitContext.Reboot)
        assertEquals(listOf(Reconciled.Interrupted(expected)), reconciler.reconcile())
        assertEquals(listOf(expected), stored())
    }

    @Test
    fun aRunWhoseProcessesAreGoneWasInterruptedWithTheAppsExitAsContext() {
        val old = record()
        store.write(old)
        val match = ExitContext.AppExit(4300, 10, 0, "[STOP APP] fully stop by user request", 1797750000500L)
        exits = listOf(
            ExitContext.AppExit(4300, 2, 9, null, 1797740000000L),
            ExitContext.AppExit(4999, 10, 0, "[FORCE STOP]", 1797750000600L),
            match,
        )
        val expected = interrupted(old, match)
        assertEquals(listOf(Reconciled.Interrupted(expected)), reconciler.reconcile())
        assertEquals(listOf(expected), stored())
    }

    @Test
    fun theFirstAppExitAfterTheRequestIsTheContext() {
        val old = record()
        store.write(old)
        val first = ExitContext.AppExit(4300, 2, 9, null, 1797750000300L)
        exits = listOf(ExitContext.AppExit(4300, 10, 0, "[FORCE STOP]", 1797750000900L), first)
        assertEquals(listOf(Reconciled.Interrupted(interrupted(old, first))), reconciler.reconcile())
    }

    @Test
    fun withoutAMatchingAppExitTheContextIsEmpty() {
        val old = record()
        store.write(old)
        exits = listOf(ExitContext.AppExit(4300, 2, 9, null, 1797740000000L))
        assertEquals(listOf(Reconciled.Interrupted(interrupted(old, null))), reconciler.reconcile())
    }

    @Test
    fun aReusedPidCountsAsGone() {
        val old = record()
        store.write(old)
        proc.add(4330, ppid = 1, start = 99999, uid = uid)
        proc.add(4350, ppid = 1, start = 40020, uid = 10999)
        proc.add(4300, ppid = 1, start = 40001, uid = uid)
        assertEquals(listOf(Reconciled.Interrupted(interrupted(old, null))), reconciler.reconcile())
    }

    @Test
    fun aZombieCountsAsGone() {
        val old = record()
        store.write(old)
        proc.add(4350, ppid = 1, state = 'Z', start = 40020, uid = uid)
        assertEquals(listOf(Reconciled.Interrupted(interrupted(old, null))), reconciler.reconcile())
    }

    @Test
    fun aSurvivingTracerLeavesTheRunUnresolvedAndUntouched() {
        val old = record()
        store.write(old)
        proc.add(4330, ppid = 1, start = 40010, uid = uid)
        assertEquals(listOf(Reconciled.Unresolved(old)), reconciler.reconcile())
        assertEquals(listOf(old), stored())
    }

    @Test
    fun aSurvivingMainLeavesTheRunUnresolved() {
        val old = record()
        store.write(old)
        proc.add(4350, ppid = 1, start = 40020, uid = uid)
        assertEquals(listOf(Reconciled.Unresolved(old)), reconciler.reconcile())
    }

    @Test
    fun anUnreadableProcessLeavesTheRunUnresolved() {
        val old = record()
        store.write(old)
        proc.add(4330, ppid = 1, start = 40010, uid = uid, statReadable = false)
        assertEquals(listOf(Reconciled.Unresolved(old)), reconciler.reconcile())
    }

    @Test
    fun aStartingRunWithoutProcessesWasInterruptedWhenItsAppIsGone() {
        val old = record(observation = Observation.STARTING, tracer = null, main = null)
        store.write(old)
        assertEquals(listOf(Reconciled.Interrupted(interrupted(old, null))), reconciler.reconcile())
    }

    @Test
    fun aRunWhoseAppProcessStillLivesIsUnresolved() {
        val old = record(observation = Observation.STARTING, tracer = null, main = null)
        store.write(old)
        proc.add(4300, ppid = 1, start = 40000, uid = uid)
        assertEquals(listOf(Reconciled.Unresolved(old)), reconciler.reconcile())
    }

    @Test
    fun anUnreadableBootIdFallsBackToTheIdentityCheck() {
        boot = null
        val gone = record(generation = 1)
        val alive = record(generation = 2, alias = "a1-busybox", tracer = ProcessIdentity(4400, 40030))
        store.write(gone)
        store.write(alive)
        proc.add(4400, ppid = 1, start = 40030, uid = uid)
        val result = reconciler.reconcile().sortedBy { it.record.alias }
        assertEquals(listOf(Reconciled.Unresolved(alive), Reconciled.Interrupted(interrupted(gone, null))), result)
    }

    @Test
    fun aDrainingRunIsReconciledLikeALiveOne() {
        val old = record(observation = Observation.DRAINING)
        store.write(old)
        assertEquals(listOf(Reconciled.Interrupted(interrupted(old, null))), reconciler.reconcile())
    }

    @Test
    fun reconcilingPrunesOldEndedRuns() {
        (1L..4L).forEach { store.write(record(generation = it, observation = Observation.ENDED)) }
        store.write(record(generation = 5))
        reconciler.reconcile()
        assertEquals(listOf(3L, 4L, 5L), stored().map { it.generation })
    }

    @Test
    fun aMainAndItsExecLeftLiveAreEachInterrupted() {
        val main = record()
        val exec = record(tracer = ProcessIdentity(4360, 40030), main = ProcessIdentity(4361, 40040))
            .copy(instance = "e%031x".format(1), role = Role.EXEC, mainInstance = main.instance)
        store.write(main)
        store.write(exec)
        val result = reconciler.reconcile().sortedBy { it.record.instance }
        assertEquals(
            listOf(Reconciled.Interrupted(interrupted(main, null)), Reconciled.Interrupted(interrupted(exec, null))),
            result,
        )
    }

    @Test
    fun aSurvivingExecLeavesItUnresolved() {
        val exec = record(tracer = ProcessIdentity(4360, 40030), main = null)
            .copy(instance = "e%031x".format(1), role = Role.EXEC, mainInstance = "%032x".format(1))
        store.write(exec)
        proc.add(4360, ppid = 1, start = 40030, uid = uid)
        assertEquals(listOf(Reconciled.Unresolved(exec)), reconciler.reconcile())
    }
}
