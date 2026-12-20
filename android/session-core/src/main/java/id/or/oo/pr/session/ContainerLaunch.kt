package id.or.oo.pr.session

data class StartOptions(
    val args: List<String> = emptyList(),
    val binds: Set<String> = setOf(DEV_BASIC),
    val graceMs: Long = DEFAULT_GRACE_MS,
) {
    companion object {
        const val DEV_BASIC = "dev-basic"
        const val DEFAULT_GRACE_MS = 10_000L
    }
}

sealed interface LaunchPlan {
    data class Ready(val program: String, val stopSignal: String?) : LaunchPlan
    data class Error(val code: String, val message: String) : LaunchPlan
}

internal object ContainerLaunch {

    fun planArgs(alias: String, options: StartOptions): List<String> = TODO()

    fun launchArgs(alias: String, options: StartOptions): List<String> = TODO()

    fun parsePlan(stdout: String): LaunchPlan = TODO()

    fun stopSignal(name: String?): Int? = TODO()

    fun exitOutcome(status: Int, lastLine: String?): Outcome = TODO()

    const val PLAN_UNREADABLE = "PLAN_UNREADABLE"
    const val STOP_SIGNAL_UNSUPPORTED = "STOP_SIGNAL_UNSUPPORTED"
    const val SPAWN_FAILED = "SPAWN_FAILED"
    const val SIGTERM = 15
    const val SIGKILL = 9
}
