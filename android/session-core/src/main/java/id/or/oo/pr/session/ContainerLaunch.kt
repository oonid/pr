package id.or.oo.pr.session

import org.json.JSONObject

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

data class ExecOptions(
    val env: Map<String, String> = emptyMap(),
    val cwd: String? = null,
    val graceMs: Long = StartOptions.DEFAULT_GRACE_MS,
)

sealed interface LaunchPlan {
    data class Ready(val program: String, val stopSignal: String?) : LaunchPlan
    data class Error(val code: String, val message: String) : LaunchPlan
}

internal object ContainerLaunch {

    fun planArgs(alias: String, options: StartOptions): List<String> =
        listOf("launch", alias, "--plan", "--json") + common(options)

    fun launchArgs(alias: String, options: StartOptions): List<String> =
        listOf("launch", alias, "--json") + common(options)

    fun execArgs(alias: String, argv: List<String>, options: ExecOptions): List<String> =
        listOf("launch", alias, "--json", "--entrypoint", argv.first(), "--bind", StartOptions.DEV_BASIC) +
            options.env.toSortedMap().flatMap { (name, value) -> listOf("--env", "$name=$value") } +
            options.cwd?.let { listOf("--cwd", it) }.orEmpty() +
            if (argv.size >= 1) listOf("--") + argv.drop(1) else emptyList()

    private fun common(options: StartOptions): List<String> =
        options.binds.sorted().flatMap { listOf("--bind", it) } +
            if (options.args.isEmpty()) emptyList() else listOf("--") + options.args

    fun parsePlan(stdout: String): LaunchPlan {
        val unreadable = LaunchPlan.Error(PLAN_UNREADABLE, stdout.trim().take(MESSAGE_LIMIT))
        val json = stdout.lineSequence().map { it.trim() }.filter { it.startsWith("{") }.toList().asReversed()
            .firstNotNullOfOrNull(::schemaJson) ?: return unreadable
        errorOf(json)?.let { return it }
        val plan = json.optJSONObject("plan") ?: return unreadable
        return runCatching {
            LaunchPlan.Ready(plan.getString("program"), if (plan.isNull("stop_signal")) null else plan.getString("stop_signal"))
        }.getOrDefault(unreadable)
    }

    fun stopSignal(name: String?): Int? {
        if (name == null) return SIGTERM
        val text = name.trim().uppercase()
        text.toIntOrNull()?.let { return it.takeIf { number -> number in 1..64 } }
        return SIGNALS[text.removePrefix("SIG")]
    }

    fun exitOutcome(status: Int, lastLine: String?): Outcome {
        if (status in 125..127) {
            lastLine?.trim()?.let(::schemaJson)?.let(::errorOf)?.let { return Outcome.Failed(it.code, it.message) }
        }
        val signal = (status - 128).takeIf { status > 128 && it <= 64 }
        return Outcome.Exited(status, signal)
    }

    private fun schemaJson(line: String): JSONObject? =
        runCatching { JSONObject(line) }.getOrNull()?.takeIf { it.optInt("schema") == 1 }

    private fun errorOf(json: JSONObject): LaunchPlan.Error? {
        val error = json.optJSONObject("error") ?: return null
        return runCatching { LaunchPlan.Error(error.getString("code"), error.optString("message")) }.getOrNull()
    }

    const val PLAN_UNREADABLE = "PLAN_UNREADABLE"
    const val STOP_SIGNAL_UNSUPPORTED = "STOP_SIGNAL_UNSUPPORTED"
    const val SPAWN_FAILED = "SPAWN_FAILED"
    const val SIGTERM = 15
    const val SIGKILL = 9
    private const val MESSAGE_LIMIT = 200

    private val SIGNALS = mapOf(
        "HUP" to 1, "INT" to 2, "QUIT" to 3, "ILL" to 4, "TRAP" to 5, "ABRT" to 6, "BUS" to 7, "FPE" to 8,
        "KILL" to 9, "USR1" to 10, "SEGV" to 11, "USR2" to 12, "PIPE" to 13, "ALRM" to 14, "TERM" to 15,
        "STKFLT" to 16, "CHLD" to 17, "CONT" to 18, "STOP" to 19, "TSTP" to 20, "TTIN" to 21, "TTOU" to 22,
        "URG" to 23, "XCPU" to 24, "XFSZ" to 25, "VTALRM" to 26, "PROF" to 27, "WINCH" to 28, "IO" to 29,
        "PWR" to 30, "SYS" to 31,
    )
}
