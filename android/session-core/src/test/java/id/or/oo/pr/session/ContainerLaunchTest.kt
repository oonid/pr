package id.or.oo.pr.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ContainerLaunchTest {

    private fun plan(program: String, stopSignal: String?) =
        "{\"schema\":1,\"plan\":{\"program\":\"$program\",\"stop_signal\":${stopSignal?.let { "\"$it\"" } ?: "null"}}}"

    private fun error(code: String, message: String) =
        "{\"schema\":1,\"error\":{\"code\":\"$code\",\"message\":\"$message\"}}"

    @Test
    fun thePlanIsAskedForAsJsonWithBasicDevices() {
        assertEquals(
            listOf("launch", "box", "--plan", "--json", "--bind", "dev-basic"),
            ContainerLaunch.planArgs("box", StartOptions()),
        )
    }

    @Test
    fun theLaunchPassesBindsInOrderThenTheProgramArguments() {
        assertEquals(
            listOf("launch", "box", "--json", "--bind", "dev-basic", "--bind", "shm", "--", "-c", "echo hi"),
            ContainerLaunch.launchArgs("box", StartOptions(args = listOf("-c", "echo hi"), binds = setOf("shm", "dev-basic"))),
        )
    }

    @Test
    fun anExecNamesItsProgramAsTheEntrypointWithBasicDevices() {
        assertEquals(
            listOf(
                "launch", "box", "--json", "--entrypoint", "nginx", "--bind", "dev-basic",
                "--env", "A=1", "--env", "B=2", "--cwd", "/srv", "--", "-t", "-q",
            ),
            ContainerLaunch.execArgs("box", listOf("nginx", "-t", "-q"), ExecOptions(env = mapOf("B" to "2", "A" to "1"), cwd = "/srv")),
        )
    }

    @Test
    fun anExecWithoutArgumentsPassesNoSeparator() {
        assertEquals(
            listOf("launch", "box", "--json", "--entrypoint", "/bin/true", "--bind", "dev-basic"),
            ContainerLaunch.execArgs("box", listOf("/bin/true"), ExecOptions()),
        )
    }

    @Test
    fun withoutBindsOrArgumentsOnlyTheNameIsPassed() {
        assertEquals(listOf("launch", "box", "--json"), ContainerLaunch.launchArgs("box", StartOptions(binds = emptySet())))
    }

    @Test
    fun aPlanGivesTheProgramAndStopSignal() {
        assertEquals(
            LaunchPlan.Ready("/usr/sbin/nginx", "SIGQUIT"),
            ContainerLaunch.parsePlan("pr-cli: note\n${plan("/usr/sbin/nginx", "SIGQUIT")}"),
        )
        assertEquals(LaunchPlan.Ready("/bin/sh", null), ContainerLaunch.parsePlan(plan("/bin/sh", null)))
    }

    @Test
    fun theLastJsonLineIsTheAnswer() {
        assertEquals(
            LaunchPlan.Ready("/bin/srv", null),
            ContainerLaunch.parsePlan("${error("EARLIER", "noise")}\n${plan("/bin/srv", null)}"),
        )
    }

    @Test
    fun aPlanErrorCarriesPrCliCode() {
        assertEquals(
            LaunchPlan.Error("CONTAINER_NOT_FOUND", "no box"),
            ContainerLaunch.parsePlan("pr-cli: launch: CONTAINER_NOT_FOUND: no box\n${error("CONTAINER_NOT_FOUND", "no box")}"),
        )
    }

    @Test
    fun outputWithoutAPlanIsUnreadable() {
        assertEquals(LaunchPlan.Error(ContainerLaunch.PLAN_UNREADABLE, "Segmentation fault"), ContainerLaunch.parsePlan("Segmentation fault\n"))
        val other = "{\"schema\":2,\"plan\":{\"program\":\"/bin/sh\",\"stop_signal\":null}}"
        assertEquals(LaunchPlan.Error(ContainerLaunch.PLAN_UNREADABLE, other), ContainerLaunch.parsePlan(other))
        val noProgram = "{\"schema\":1,\"plan\":{\"stop_signal\":null}}"
        assertEquals(LaunchPlan.Error(ContainerLaunch.PLAN_UNREADABLE, noProgram), ContainerLaunch.parsePlan(noProgram))
    }

    @Test
    fun stopSignalsAreReadByNameOrNumber() {
        assertEquals(15, ContainerLaunch.stopSignal(null))
        assertEquals(3, ContainerLaunch.stopSignal("SIGQUIT"))
        assertEquals(3, ContainerLaunch.stopSignal("quit"))
        assertEquals(28, ContainerLaunch.stopSignal("SIGWINCH"))
        assertEquals(9, ContainerLaunch.stopSignal("9"))
        assertEquals(1, ContainerLaunch.stopSignal("1"))
        assertEquals(64, ContainerLaunch.stopSignal("64"))
        assertNull(ContainerLaunch.stopSignal("0"))
        assertNull(ContainerLaunch.stopSignal("65"))
        assertNull(ContainerLaunch.stopSignal("SIGRTMIN+3"))
    }

    @Test
    fun aLaunchErrorExitIsAFailure() {
        val line = error("NO_COMMAND", "nothing to run")
        assertEquals(Outcome.Failed("NO_COMMAND", "nothing to run"), ContainerLaunch.exitOutcome(125, line))
        assertEquals(Outcome.Failed("NO_COMMAND", "nothing to run"), ContainerLaunch.exitOutcome(127, line))
        assertEquals(Outcome.Exited(124, null), ContainerLaunch.exitOutcome(124, line))
        assertEquals(Outcome.Exited(128, null), ContainerLaunch.exitOutcome(128, line))
    }

    @Test
    fun otherExitsAreTheMainsStatus() {
        assertEquals(Outcome.Exited(0, null), ContainerLaunch.exitOutcome(0, null))
        assertEquals(Outcome.Exited(127, null), ContainerLaunch.exitOutcome(127, "sh: srv: not found"))
        assertEquals(Outcome.Exited(126, null), ContainerLaunch.exitOutcome(126, "{\"schema\":1}"))
        assertEquals(Outcome.Exited(128, null), ContainerLaunch.exitOutcome(128, null))
        assertEquals(Outcome.Exited(129, 1), ContainerLaunch.exitOutcome(129, null))
        assertEquals(Outcome.Exited(143, 15), ContainerLaunch.exitOutcome(143, null))
        assertEquals(Outcome.Exited(192, 64), ContainerLaunch.exitOutcome(192, null))
        assertEquals(Outcome.Exited(193, null), ContainerLaunch.exitOutcome(193, null))
    }
}
