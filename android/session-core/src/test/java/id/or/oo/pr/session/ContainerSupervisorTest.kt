package id.or.oo.pr.session

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.ByteArrayInputStream
import java.io.IOException
import java.io.InputStream
import java.util.Collections
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit

class ContainerSupervisorTest {

    @get:Rule
    val folder = TemporaryFolder()

    private class FakeProcess(override val pid: Int, text: String) : ContainerProcess {
        private val status = CompletableFuture<Int>()
        override val output: InputStream = ByteArrayInputStream(text.toByteArray())
        override fun isAlive(): Boolean = !status.isDone
        override fun waitFor(): Int = status.get()
        fun exit(code: Int) {
            status.complete(code)
        }
    }

    private val store by lazy { RuntimeStore(folder.newFolder("pr-runtime")) }
    private val proc = FakeProcFs(childrenFiles = true)
    private val self = ProcessIdentity(4300, 40000)
    private val tracer = ProcessIdentity(5000, 50000)
    private val main = ProcessIdentity(5001, 50010)
    private val now = 1797760000000L
    @Volatile private var tick = now

    private var planLines = listOf(plan(null))
    private var planError: Exception? = null
    private var spawnError: Exception? = null
    private var output = ""
    private var withMain = true
    private var exitAtSpawn: Int? = null
    private var onSignal: (pid: Int, signal: Int) -> Unit = { _, _ -> }
    private var recordsAtSpawn = emptyList<RuntimeRecord>()
    private var instances = 0
    private val commands = mutableListOf<List<String>>()
    private val spawned = mutableListOf<List<String>>()
    private val processes = ConcurrentHashMap<Int, FakeProcess>()
    private val signals: MutableList<Pair<Int, Int>> = Collections.synchronizedList(mutableListOf())

    private val process get() = processes.getValue(tracer.pid)

    private val supervisor by lazy {
        ContainerSupervisor(
            store,
            prCli = DistroCommand { args, onLine ->
                commands += args
                planError?.let { throw it }
                planLines.forEach(onLine)
                0
            },
            spawn = { args ->
                recordsAtSpawn = store.records(args[1])
                spawnError?.let { throw it }
                val k = spawned.size
                spawned += args
                val pid = tracer.pid + 10 * k
                proc.add(pid, ppid = self.pid, start = tracer.start + 10 * k)
                if (withMain) proc.add(pid + 1, ppid = pid, start = main.start + 10 * k)
                FakeProcess(pid, output).also { fake ->
                    processes[pid] = fake
                    exitAtSpawn?.let(fake::exit)
                }
            },
            proc = proc,
            signal = { pid, number ->
                signals += pid to number
                onSignal(pid, number)
            },
            self = self,
            uid = 10200,
            bootId = { "boot-a" },
            clock = { tick },
            newInstance = { "%032x".format(++instances) },
            mainWaitMs = 2_000,
            killWaitMs = 100,
            pollMs = 5,
        )
    }

    private fun plan(stopSignal: String?) =
        "{\"schema\":1,\"plan\":{\"program\":\"/bin/srv\",\"stop_signal\":${stopSignal?.let { "\"$it\"" } ?: "null"}}}"

    private fun error(code: String, message: String) =
        "{\"schema\":1,\"error\":{\"code\":\"$code\",\"message\":\"$message\"}}"

    private fun instance(n: Int) = "%032x".format(n)

    private fun last(alias: String = "box") = store.records(alias).last()

    private fun eventually(check: () -> Boolean) {
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(5)
        while (!check()) {
            assertTrue("condition not met in time", System.nanoTime() < deadline)
            Thread.sleep(5)
        }
    }

    private fun exitOnStopSignal() {
        onSignal = { pid, number -> if (number == ContainerLaunch.SIGTERM) processes[pid - 1]?.exit(143) }
    }

    @Test
    fun theRecordIsWrittenBeforeTheSpawnAndTheRunGoesLive() = runBlocking {
        val options = StartOptions(args = listOf("-g", "daemon off;"))
        assertEquals(StartResult.Started(instance(1)), supervisor.start("box", options))
        val requested = RuntimeRecord(
            "box", instance(1), 1, Desired.RUN, Observation.STARTING, null, "boot-a", 10200, self, null, null, now, null,
        )
        assertEquals(listOf(requested), recordsAtSpawn)
        assertEquals(listOf(requested.copy(observation = Observation.LIVE, tracer = tracer, main = main)), store.records("box"))
        assertEquals(listOf(ContainerLaunch.planArgs("box", options)), commands)
        assertEquals(listOf(ContainerLaunch.launchArgs("box", options)), spawned)
        assertEquals(listOf("box"), supervisor.running.value)
    }

    @Test
    fun aPlanErrorFailsWithoutSpawning() = runBlocking {
        planLines = listOf("pr-cli: launch: CONTAINER_NOT_FOUND: no box", error("CONTAINER_NOT_FOUND", "no box"))
        assertEquals(StartResult.Failed(instance(1), "CONTAINER_NOT_FOUND", "no box"), supervisor.start("box"))
        assertEquals(emptyList<List<String>>(), spawned)
        assertEquals(Observation.ENDED, last().observation)
        assertEquals(Outcome.Failed("CONTAINER_NOT_FOUND", "no box"), last().outcome)
        assertEquals(now, last().endedAt)
        assertEquals(emptyList<String>(), supervisor.running.value)
    }

    @Test
    fun aPlanThatCannotBeAskedForFails() = runBlocking {
        planError = IOException("pr-cli is missing")
        assertEquals(StartResult.Failed(instance(1), ContainerLaunch.PLAN_UNREADABLE, "pr-cli is missing"), supervisor.start("box"))
        assertEquals(emptyList<List<String>>(), spawned)
        assertEquals(Outcome.Failed(ContainerLaunch.PLAN_UNREADABLE, "pr-cli is missing"), last().outcome)
    }

    @Test
    fun anUnsupportedStopSignalFailsWithoutSpawning() = runBlocking {
        planLines = listOf(plan("SIGRTMIN+3"))
        assertEquals(StartResult.Failed(instance(1), ContainerLaunch.STOP_SIGNAL_UNSUPPORTED, "SIGRTMIN+3"), supervisor.start("box"))
        assertEquals(emptyList<List<String>>(), spawned)
        assertEquals(Observation.ENDED, last().observation)
    }

    @Test
    fun aSpawnThatFailsIsRecorded() = runBlocking {
        spawnError = IOException("denied")
        assertEquals(StartResult.Failed(instance(1), ContainerLaunch.SPAWN_FAILED, "denied"), supervisor.start("box"))
        assertEquals(Outcome.Failed(ContainerLaunch.SPAWN_FAILED, "denied"), last().outcome)
        assertEquals(emptyList<String>(), supervisor.running.value)
    }

    @Test
    fun aLaunchErrorBeforeTheMainIsAFailure() = runBlocking {
        withMain = false
        output = "pr-cli: launch: NO_COMMAND: none\n${error("NO_COMMAND", "none")}\n"
        exitAtSpawn = 125
        assertEquals(StartResult.Failed(instance(1), "NO_COMMAND", "none"), supervisor.start("box"))
        assertEquals(Observation.ENDED, last().observation)
        assertEquals(Outcome.Failed("NO_COMMAND", "none"), last().outcome)
        assertEquals(null, last().main)
        assertEquals(emptyList<String>(), supervisor.running.value)
    }

    @Test
    fun aRunningAliasIsNotStartedTwice() = runBlocking {
        supervisor.start("box")
        assertEquals(StartResult.AlreadyRunning(instance(1)), supervisor.start("box"))
        assertEquals(1, spawned.size)
    }

    @Test
    fun aRunLeftByAnotherAppProcessBlocksTheStart() = runBlocking {
        val left = RuntimeRecord(
            "box", instance(77), 1, Desired.RUN, Observation.LIVE, null, "boot-a", 10200,
            ProcessIdentity(4200, 30000), ProcessIdentity(4210, 30010), ProcessIdentity(4211, 30020), now - 5, null,
        )
        store.write(left)
        assertEquals(StartResult.AlreadyRunning(instance(77)), supervisor.start("box"))
        assertEquals(emptyList<List<String>>(), commands)
    }

    @Test
    fun anExitIsRecordedWithItsStatus() = runBlocking {
        supervisor.start("box")
        process.exit(3)
        eventually { supervisor.running.value.isEmpty() }
        assertEquals(Observation.ENDED, last().observation)
        assertEquals(Outcome.Exited(3, null), last().outcome)
        assertEquals(now, last().endedAt)
        assertEquals(Desired.RUN, last().desired)
    }

    @Test
    fun aStopSendsTheStopSignalToTheMain() = runBlocking {
        exitOnStopSignal()
        supervisor.start("box")
        assertEquals(StopResult.Ended(Outcome.Stopped), supervisor.stop("box"))
        assertEquals(listOf(main.pid to ContainerLaunch.SIGTERM), signals.toList())
        assertEquals(Desired.STOP, last().desired)
        assertEquals(Observation.ENDED, last().observation)
        assertEquals(Outcome.Stopped, last().outcome)
        assertEquals(emptyList<String>(), supervisor.running.value)
    }

    @Test
    fun theImagesStopSignalIsSent() = runBlocking {
        planLines = listOf(plan("SIGQUIT"))
        onSignal = { _, number -> if (number == 3) process.exit(131) }
        supervisor.start("box")
        assertEquals(StopResult.Ended(Outcome.Stopped), supervisor.stop("box"))
        assertEquals(listOf(main.pid to 3), signals.toList())
    }

    @Test
    fun afterTheGraceTheMainIsKilled() = runBlocking {
        onSignal = { pid, number -> if (pid == main.pid && number == ContainerLaunch.SIGKILL) process.exit(137) }
        supervisor.start("box", StartOptions(graceMs = 50))
        assertEquals(StopResult.Ended(Outcome.Killed), supervisor.stop("box"))
        assertEquals(listOf(main.pid to ContainerLaunch.SIGTERM, main.pid to ContainerLaunch.SIGKILL), signals.toList())
        assertEquals(Outcome.Killed, last().outcome)
    }

    @Test
    fun aGraceGivenToStopReplacesTheStartOne() = runBlocking {
        onSignal = { pid, number -> if (pid == main.pid && number == ContainerLaunch.SIGKILL) process.exit(137) }
        supervisor.start("box")
        val began = System.nanoTime()
        assertEquals(StopResult.Ended(Outcome.Killed), supervisor.stop("box", graceMs = 50))
        assertTrue(System.nanoTime() - began < TimeUnit.SECONDS.toNanos(5))
    }

    @Test
    fun aMainThatOutlivesTheKillIsLeftToTheTracerBackstop() = runBlocking {
        onSignal = { pid, number -> if (pid == tracer.pid && number == 3) process.exit(131) }
        supervisor.start("box", StartOptions(graceMs = 50))
        assertEquals(StopResult.Ended(Outcome.Killed), supervisor.stop("box"))
        assertEquals(
            listOf(main.pid to ContainerLaunch.SIGTERM, main.pid to ContainerLaunch.SIGKILL, tracer.pid to 3),
            signals.take(3),
        )
    }

    @Test
    fun aTracerThatNeverExitsLeavesTheRunUnknownUntilItDoes() = runBlocking {
        supervisor.start("box", StartOptions(graceMs = 50))
        assertEquals(StopResult.Ended(Outcome.Unknown), supervisor.stop("box"))
        assertEquals(Observation.DRAINING, last().observation)
        assertEquals(Outcome.Unknown, last().outcome)
        assertEquals(Desired.STOP, last().desired)
        assertEquals(listOf("box"), supervisor.running.value)
        assertEquals(StartResult.AlreadyRunning(instance(1)), supervisor.start("box"))
        process.exit(137)
        eventually { supervisor.running.value.isEmpty() }
        assertEquals(Observation.ENDED, last().observation)
        assertEquals(Outcome.Killed, last().outcome)
    }

    @Test
    fun aMainWithAnotherStartTimeIsNotSignalled() = runBlocking {
        onSignal = { pid, number -> if (pid == tracer.pid && number == 3) process.exit(131) }
        supervisor.start("box", StartOptions(graceMs = 50))
        proc.add(main.pid, ppid = tracer.pid, start = main.start + 1)
        assertEquals(StopResult.Ended(Outcome.Killed), supervisor.stop("box"))
        assertEquals(tracer.pid to 3, signals.first())
    }

    @Test
    fun aMainWithAnotherParentIsNotSignalled() = runBlocking {
        onSignal = { pid, number -> if (pid == tracer.pid && number == 3) process.exit(131) }
        supervisor.start("box", StartOptions(graceMs = 50))
        proc.add(main.pid, ppid = 1, start = main.start)
        assertEquals(StopResult.Ended(Outcome.Killed), supervisor.stop("box"))
        assertEquals(tracer.pid to 3, signals.first())
    }

    @Test
    fun stoppingAnAliasThatIsNotRunningChangesNothing() = runBlocking {
        assertEquals(StopResult.NotRunning, supervisor.stop("box"))
        assertEquals(emptyList<RuntimeRecord>(), store.records("box"))
        assertEquals(emptyList<Pair<Int, Int>>(), signals.toList())
    }

    @Test
    fun stopAllStopsEveryContainer() = runBlocking {
        exitOnStopSignal()
        supervisor.start("a")
        supervisor.start("b")
        assertEquals(listOf("a", "b"), supervisor.running.value)
        assertEquals(List(2) { StopResult.Ended(Outcome.Stopped) }, supervisor.stopAll())
        assertEquals(setOf(main.pid to 15, main.pid + 10 to 15), signals.toSet())
        assertEquals(emptyList<String>(), supervisor.running.value)
    }

    @Test
    fun theStatusShowsTheRecordAndTheLog() = runBlocking {
        output = "hello\n"
        supervisor.start("box")
        eventually { supervisor.status("box").log == "hello\n" }
        assertEquals(Observation.LIVE, supervisor.status("box").record?.observation)
        process.exit(0)
        eventually { supervisor.running.value.isEmpty() }
        assertEquals(ContainerStatus(last(), "hello\n"), supervisor.status("box"))
        assertEquals("hello\n", store.logFile("box", instance(1)).readText())
        assertEquals(ContainerStatus(null, ""), supervisor.status("none"))
    }

    @Test
    fun onlyTheNewestEndedRunsAreKept() = runBlocking {
        repeat(4) {
            supervisor.start("box")
            processes.getValue(tracer.pid + 10 * it).exit(0)
            eventually { supervisor.running.value.isEmpty() }
        }
        assertEquals(listOf(2L, 3L, 4L), store.records("box").map { it.generation })
    }

    @Test
    fun aNamePrCliWouldRefuseIsRefused() = runBlocking {
        assertEquals(StartResult.Failed(null, ContainerSupervisor.INVALID_NAME, "../x"), supervisor.start("../x"))
        assertEquals(StopResult.NotRunning, supervisor.stop("../x"))
        assertEquals(ContainerStatus(null, ""), supervisor.status("../x"))
        assertEquals(emptyList<List<String>>(), commands)
    }

    private val execTracer = ProcessIdentity(tracer.pid + 10, tracer.start + 10)
    private val execMain = ProcessIdentity(main.pid + 10, main.start + 10)
    private val execProcess get() = processes.getValue(execTracer.pid)

    private fun execRecord() = store.records("box").single { it.role == Role.EXEC }

    private fun awaitExecLive() = eventually {
        store.records("box").any { it.role == Role.EXEC && it.observation == Observation.LIVE }
    }

    @Test
    fun anExecRunsBesideALiveMainWithItsOwnRecordAndLog() = runBlocking {
        supervisor.start("box")
        output = "syntax is ok\n"
        val result = async(Dispatchers.IO) { supervisor.exec("box", listOf("nginx", "-t")) }
        awaitExecLive()
        val live = execRecord()
        assertEquals(Role.EXEC, live.role)
        assertEquals(instance(1), live.mainInstance)
        assertEquals(1L, live.generation)
        assertEquals(execTracer, live.tracer)
        assertEquals(execMain, live.main)
        execProcess.exit(0)
        assertEquals(ExecResult.Ended(instance(2), Outcome.Exited(0, null), "syntax is ok\n"), result.await())
        assertEquals(ContainerLaunch.execArgs("box", listOf("nginx", "-t"), ExecOptions()), spawned[1])
        assertEquals(Observation.ENDED, execRecord().observation)
        assertEquals(Outcome.Exited(0, null), execRecord().outcome)
        assertEquals("syntax is ok\n", store.logFile("box", instance(2)).readText())
        assertEquals(listOf("box"), supervisor.running.value)
        assertEquals(Observation.LIVE, store.records("box").single { it.role == Role.MAIN }.observation)
    }

    @Test
    fun anExecWithoutALiveMainIsNotRunning() = runBlocking {
        assertEquals(ExecResult.NotRunning, supervisor.exec("box", listOf("nginx", "-t")))
        assertEquals(emptyList<List<String>>(), spawned)
        assertEquals(emptyList<RuntimeRecord>(), store.records("box"))
    }

    @Test
    fun anExecIntoADrainingMainIsNotRunning() = runBlocking {
        supervisor.start("box", StartOptions(graceMs = 50))
        assertEquals(StopResult.Ended(Outcome.Unknown), supervisor.stop("box"))
        assertEquals(ExecResult.NotRunning, supervisor.exec("box", listOf("nginx", "-t")))
        assertEquals(1, spawned.size)
    }

    @Test
    fun anExecLaunchErrorIsAFailure() = runBlocking {
        supervisor.start("box")
        withMain = false
        output = "pr-cli: launch: CONTAINER_BUSY: busy\n${error("CONTAINER_BUSY", "busy")}\n"
        exitAtSpawn = 125
        assertEquals(ExecResult.Failed(instance(2), "CONTAINER_BUSY", "busy"), supervisor.exec("box", listOf("nginx", "-t")))
        assertEquals(Outcome.Failed("CONTAINER_BUSY", "busy"), execRecord().outcome)
        assertEquals(listOf("box"), supervisor.running.value)
    }

    @Test
    fun aStopEndsTheExecsBeforeTheMain() = runBlocking {
        exitOnStopSignal()
        supervisor.start("box")
        val result = async(Dispatchers.IO) { supervisor.exec("box", listOf("sleep", "3600")) }
        awaitExecLive()
        assertEquals(StopResult.Ended(Outcome.Stopped), supervisor.stop("box"))
        assertEquals(listOf(execMain.pid to ContainerLaunch.SIGTERM, main.pid to ContainerLaunch.SIGTERM), signals.toList())
        assertEquals(ExecResult.Ended(instance(2), Outcome.Stopped, ""), result.await())
        assertEquals(Desired.STOP, execRecord().desired)
        assertEquals(Outcome.Stopped, execRecord().outcome)
        assertEquals(emptyList<String>(), supervisor.running.value)
    }

    @Test
    fun anExecGetsItsOwnGraceBeforeTheKill() = runBlocking {
        onSignal = { pid, number ->
            if (pid == execMain.pid && number == ContainerLaunch.SIGKILL) execProcess.exit(137)
            if (pid == main.pid && number == ContainerLaunch.SIGTERM) process.exit(143)
        }
        supervisor.start("box")
        val result = async(Dispatchers.IO) { supervisor.exec("box", listOf("sleep", "3600"), ExecOptions(graceMs = 50)) }
        awaitExecLive()
        assertEquals(StopResult.Ended(Outcome.Stopped), supervisor.stop("box"))
        assertEquals(
            listOf(
                execMain.pid to ContainerLaunch.SIGTERM,
                execMain.pid to ContainerLaunch.SIGKILL,
                main.pid to ContainerLaunch.SIGTERM,
            ),
            signals.toList(),
        )
        assertEquals(Outcome.Killed, (result.await() as ExecResult.Ended).outcome)
    }

    @Test
    fun theMainEndingDrainsItsExecsAndAdmissionReopensAfterTheLast() = runBlocking {
        supervisor.start("box")
        val result = async(Dispatchers.IO) { supervisor.exec("box", listOf("sleep", "3600"), ExecOptions(graceMs = 50)) }
        awaitExecLive()
        process.exit(0)
        eventually { execRecord().outcome == Outcome.Unknown }
        val mainRecord = store.records("box").single { it.role == Role.MAIN }
        assertEquals(Observation.ENDED, mainRecord.observation)
        assertEquals(Outcome.Exited(0, null), mainRecord.outcome)
        assertEquals(Observation.DRAINING, execRecord().observation)
        assertTrue(execMain.pid to ContainerLaunch.SIGTERM in signals)
        assertEquals(listOf("box"), supervisor.running.value)
        assertEquals(StartResult.AlreadyRunning(instance(1)), supervisor.start("box"))
        assertEquals(ExecResult.NotRunning, supervisor.exec("box", listOf("true")))
        eventually { result.isCompleted }
        assertEquals(ExecResult.Ended(instance(2), Outcome.Unknown, ""), result.await())
        execProcess.exit(137)
        eventually { supervisor.running.value.isEmpty() }
        assertEquals(Outcome.Killed, execRecord().outcome)
        assertEquals(StartResult.Started(instance(3)), supervisor.start("box"))
    }

    @Test
    fun cancellingAnExecStopsItAndLeavesTheMain() = runBlocking {
        exitOnStopSignal()
        supervisor.start("box")
        val call = async(Dispatchers.IO) { supervisor.exec("box", listOf("sleep", "3600")) }
        awaitExecLive()
        call.cancel()
        call.join()
        assertEquals(listOf(execMain.pid to ContainerLaunch.SIGTERM), signals.toList())
        assertEquals(Observation.ENDED, execRecord().observation)
        assertEquals(Outcome.Stopped, execRecord().outcome)
        assertEquals(Observation.LIVE, store.records("box").single { it.role == Role.MAIN }.observation)
        assertEquals(listOf("box"), supervisor.running.value)
    }

    @Test
    fun aStopWhoseCallerIsCancelledStillFinishes() = runBlocking {
        onSignal = { pid, number -> if (pid == main.pid && number == ContainerLaunch.SIGKILL) process.exit(137) }
        supervisor.start("box", StartOptions(graceMs = 200))
        val call = async(Dispatchers.IO) { supervisor.stop("box") }
        eventually { signals.isNotEmpty() }
        call.cancel()
        eventually { supervisor.running.value.isEmpty() }
        assertEquals(Observation.ENDED, last().observation)
        assertEquals(Outcome.Killed, last().outcome)
    }

    @Test
    fun theStatusShowsTheMainRatherThanAnExec() = runBlocking {
        supervisor.start("box")
        tick = now + 1
        val result = async(Dispatchers.IO) { supervisor.exec("box", listOf("true")) }
        awaitExecLive()
        execProcess.exit(0)
        result.await()
        process.exit(0)
        eventually { supervisor.running.value.isEmpty() }
        assertEquals(instance(1), supervisor.status("box").record?.instance)
    }

    @Test
    fun anExecLeftByAnotherAppProcessBlocksStartAndExec() = runBlocking {
        val left = RuntimeRecord(
            "box", instance(77), 1, Desired.RUN, Observation.LIVE, null, "boot-a", 10200,
            ProcessIdentity(4200, 30000), ProcessIdentity(4210, 30010), ProcessIdentity(4211, 30020), now - 5, null,
            role = Role.EXEC, mainInstance = instance(76),
        )
        store.write(left)
        assertEquals(StartResult.AlreadyRunning(instance(77)), supervisor.start("box"))
        assertEquals(ExecResult.NotRunning, supervisor.exec("box", listOf("true")))
        assertEquals(emptyList<List<String>>(), spawned)
    }

    @Test
    fun anExecNeedsAValidNameAndAProgram() = runBlocking {
        assertEquals(ExecResult.Failed(null, ContainerSupervisor.INVALID_NAME, "../x"), supervisor.exec("../x", listOf("true")))
        supervisor.start("box")
        assertEquals(ExecResult.Failed(null, ContainerSupervisor.NO_COMMAND, ""), supervisor.exec("box", emptyList()))
        assertEquals(1, spawned.size)
    }

    @Test
    fun aStopWhileTheEndedMainDrainsKeepsTheMainsOutcome() = runBlocking {
        onSignal = { pid, number -> if (pid == execMain.pid && number == ContainerLaunch.SIGKILL) execProcess.exit(137) }
        supervisor.start("box")
        val result = async(Dispatchers.IO) { supervisor.exec("box", listOf("sleep", "3600"), ExecOptions(graceMs = 1_000)) }
        awaitExecLive()
        process.exit(0)
        eventually { execMain.pid to ContainerLaunch.SIGTERM in signals }
        assertEquals(StopResult.Ended(Outcome.Exited(0, null)), supervisor.stop("box"))
        assertEquals(listOf(execMain.pid to ContainerLaunch.SIGTERM, execMain.pid to ContainerLaunch.SIGKILL), signals.toList())
        assertEquals(Outcome.Exited(0, null), store.records("box").single { it.role == Role.MAIN }.outcome)
        assertEquals(Outcome.Killed, (result.await() as ExecResult.Ended).outcome)
        assertEquals(emptyList<String>(), supervisor.running.value)
    }

    @Test
    fun aMainLeftByAnotherAppProcessIsNamedBeforeItsExec() = runBlocking {
        val app = ProcessIdentity(4200, 30000)
        val leftMain = RuntimeRecord(
            "box", instance(76), 1, Desired.RUN, Observation.LIVE, null, "boot-a", 10200,
            app, ProcessIdentity(4210, 30010), ProcessIdentity(4211, 30020), now - 10, null,
        )
        val leftExec = RuntimeRecord(
            "box", instance(77), 1, Desired.RUN, Observation.LIVE, null, "boot-a", 10200,
            app, ProcessIdentity(4220, 30030), ProcessIdentity(4221, 30040), now - 5, null,
            role = Role.EXEC, mainInstance = instance(76),
        )
        store.write(leftExec)
        store.write(leftMain)
        assertEquals(StartResult.AlreadyRunning(instance(76)), supervisor.start("box"))
    }
}
