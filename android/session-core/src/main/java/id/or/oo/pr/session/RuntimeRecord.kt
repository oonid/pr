package id.or.oo.pr.session

import org.json.JSONObject

data class ProcessIdentity(val pid: Int, val start: Long)

enum class Desired { RUN, STOP }

enum class Observation { STARTING, LIVE, DRAINING, ENDED }

enum class Role { MAIN, EXEC }

sealed interface ExitContext {
    data object Reboot : ExitContext
    data class AppExit(val pid: Int, val reason: Int, val status: Int, val description: String?, val timestamp: Long) : ExitContext
}

sealed interface Outcome {
    data class Exited(val code: Int, val signal: Int?) : Outcome
    data class Failed(val code: String, val message: String) : Outcome
    data object Stopped : Outcome
    data object Killed : Outcome
    data class Interrupted(val context: ExitContext?) : Outcome
    data object Unknown : Outcome
}

data class RuntimeRecord(
    val alias: String,
    val instance: String,
    val generation: Long,
    val desired: Desired,
    val observation: Observation,
    val outcome: Outcome?,
    val bootId: String?,
    val uid: Int,
    val app: ProcessIdentity,
    val tracer: ProcessIdentity?,
    val main: ProcessIdentity?,
    val requestedAt: Long,
    val endedAt: Long?,
    val role: Role = Role.MAIN,
    val mainInstance: String? = null,
)

object RuntimeRecordJson {
    const val SCHEMA = 1

    fun encode(record: RuntimeRecord): String = JSONObject()
        .put("schema", SCHEMA)
        .put("alias", record.alias)
        .put("instance", record.instance)
        .put("generation", record.generation)
        .put("desired", record.desired.name.lowercase())
        .put("observation", record.observation.name.lowercase())
        .put("outcome", record.outcome?.let(::outcomeJson) ?: JSONObject.NULL)
        .put("boot_id", record.bootId ?: JSONObject.NULL)
        .put("uid", record.uid)
        .put("app", identityJson(record.app))
        .put("tracer", record.tracer?.let(::identityJson) ?: JSONObject.NULL)
        .put("main", record.main?.let(::identityJson) ?: JSONObject.NULL)
        .put("requested_at", record.requestedAt)
        .put("ended_at", record.endedAt ?: JSONObject.NULL)
        .put("role", record.role.name.lowercase())
        .apply { record.mainInstance?.let { put("main_instance", it) } }
        .toString()

    fun decode(text: String): RuntimeRecord? = runCatching {
        val json = JSONObject(text)
        if (json.getInt("schema") != SCHEMA) return null
        RuntimeRecord(
            alias = json.getString("alias"),
            instance = json.getString("instance"),
            generation = json.getLong("generation"),
            desired = Desired.valueOf(json.getString("desired").uppercase()),
            observation = Observation.valueOf(json.getString("observation").uppercase()),
            outcome = json.optObject("outcome")?.let(::outcomeOf),
            bootId = if (json.isNull("boot_id")) null else json.getString("boot_id"),
            uid = json.getInt("uid"),
            app = identityOf(json.getJSONObject("app")),
            tracer = json.optObject("tracer")?.let(::identityOf),
            main = json.optObject("main")?.let(::identityOf),
            requestedAt = json.getLong("requested_at"),
            endedAt = if (json.isNull("ended_at")) null else json.getLong("ended_at"),
            role = Role.valueOf(json.optString("role", "main").uppercase()),
            mainInstance = if (json.has("main_instance") && !json.isNull("main_instance")) json.getString("main_instance") else null,
        )
    }.getOrNull()

    private fun JSONObject.optObject(key: String): JSONObject? = if (isNull(key)) null else getJSONObject(key)

    private fun identityJson(identity: ProcessIdentity) = JSONObject().put("pid", identity.pid).put("start", identity.start)

    private fun identityOf(json: JSONObject) = ProcessIdentity(json.getInt("pid"), json.getLong("start"))

    private fun outcomeJson(outcome: Outcome): JSONObject = when (outcome) {
        is Outcome.Exited -> JSONObject().put("kind", "exited").put("code", outcome.code).put("signal", outcome.signal ?: JSONObject.NULL)
        is Outcome.Failed -> JSONObject().put("kind", "failed").put("code", outcome.code).put("message", outcome.message)
        Outcome.Stopped -> JSONObject().put("kind", "stopped")
        Outcome.Killed -> JSONObject().put("kind", "killed")
        is Outcome.Interrupted -> JSONObject().put("kind", "interrupted").put("context", outcome.context?.let(::contextJson) ?: JSONObject.NULL)
        Outcome.Unknown -> JSONObject().put("kind", "unknown")
    }

    private fun outcomeOf(json: JSONObject): Outcome = when (val kind = json.getString("kind")) {
        "exited" -> Outcome.Exited(json.getInt("code"), if (json.isNull("signal")) null else json.getInt("signal"))
        "failed" -> Outcome.Failed(json.getString("code"), json.getString("message"))
        "stopped" -> Outcome.Stopped
        "killed" -> Outcome.Killed
        "interrupted" -> Outcome.Interrupted(json.optObject("context")?.let(::contextOf))
        "unknown" -> Outcome.Unknown
        else -> throw IllegalArgumentException("unknown outcome: $kind")
    }

    private fun contextJson(context: ExitContext): JSONObject = when (context) {
        ExitContext.Reboot -> JSONObject().put("kind", "reboot")
        is ExitContext.AppExit -> JSONObject()
            .put("kind", "app_exit")
            .put("pid", context.pid)
            .put("reason", context.reason)
            .put("status", context.status)
            .put("description", context.description ?: JSONObject.NULL)
            .put("timestamp", context.timestamp)
    }

    private fun contextOf(json: JSONObject): ExitContext = when (val kind = json.getString("kind")) {
        "reboot" -> ExitContext.Reboot
        "app_exit" -> ExitContext.AppExit(
            pid = json.getInt("pid"),
            reason = json.getInt("reason"),
            status = json.getInt("status"),
            description = if (json.isNull("description")) null else json.getString("description"),
            timestamp = json.getLong("timestamp"),
        )
        else -> throw IllegalArgumentException("unknown exit context: $kind")
    }
}
