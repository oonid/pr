package id.or.oo.pr.session

enum class Seen { SAME, REUSED, ZOMBIE, GONE, UNKNOWN }

internal fun startTime(stat: String): Long? =
    stat.substringAfterLast(')', missingDelimiterValue = "").trim().split(' ').getOrNull(19)?.toLongOrNull()

internal fun realUid(status: String): Int? =
    status.lineSequence().firstOrNull { it.startsWith("Uid:") }
        ?.substringAfter(':')?.trim()?.split(Regex("\\s+"))?.firstOrNull()?.toIntOrNull()

fun observe(recorded: ProcessIdentity, uid: Int, proc: ProcFs): Seen {
    val stat = proc.stat(recorded.pid)
    val status = proc.status(recorded.pid)
    if (stat == null || status == null) return if (proc.exists(recorded.pid)) Seen.UNKNOWN else Seen.GONE
    val start = startTime(stat) ?: return Seen.UNKNOWN
    val owner = realUid(status) ?: return Seen.UNKNOWN
    | owner != uid)|if (start != recorded.start && owner != uid)|| owner != uid) return Seen.REUSED
    val state = processState(stat)
    return if (state == 'Z' || state == 'X') Seen.ZOMBIE else Seen.SAME
}
