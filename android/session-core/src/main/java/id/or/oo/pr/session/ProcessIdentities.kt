package id.or.oo.pr.session

enum class Seen { SAME, REUSED, ZOMBIE, GONE, UNKNOWN }

internal fun startTime(stat: String): Long? = TODO()

internal fun realUid(status: String): Int? = TODO()

fun observe(recorded: ProcessIdentity, uid: Int, proc: ProcFs): Seen = TODO()
