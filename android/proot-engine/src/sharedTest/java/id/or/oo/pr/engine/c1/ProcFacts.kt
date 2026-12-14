package id.or.oo.pr.engine.c1

data class ProcStat(val pid: Int, val state: Char, val ppid: Int, val startTicks: Long)

enum class Identity { SAME, REUSED, ZOMBIE, GONE }

object ProcFacts {

    fun parseStat(text: String): ProcStat? {
        val open = text.indexOf('(')
        val close = text.lastIndexOf(')')
        if (open <= 0 || close < open) return null
        val pid = text.substring(0, open).trim().toIntOrNull() ?: return null
        val fields = text.substring(close + 1).trim().split(' ')
        if (fields.size < 20) return null
        val state = fields[0].singleOrNull() ?: return null
        val ppid = fields[1].toIntOrNull() ?: return null
        val start = fields[19].toLongOrNull() ?: return null
        return ProcStat(pid, state, ppid, start)
    }

    fun tracerPid(status: String): Int? = field(status, "TracerPid")?.toIntOrNull()

    fun uid(status: String): Int? = field(status, "Uid")?.split(Regex("\\s+"))?.firstOrNull()?.toIntOrNull()

    fun identity(recordedStart: Long, current: ProcStat?): Identity = when {
        current == null || current.state == 'X' -> Identity.GONE
        current.state == 'Z' -> Identity.ZOMBIE
        current.startTicks == recordedStart -> Identity.SAME
        else -> Identity.REUSED
    }

    private fun field(status: String, name: String): String? =
        status.lineSequence().firstOrNull { it.startsWith("$name:") }?.substringAfter(':')?.trim()
}
