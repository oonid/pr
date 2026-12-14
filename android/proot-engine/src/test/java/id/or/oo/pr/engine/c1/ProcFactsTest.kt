package id.or.oo.pr.engine.c1

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ProcFactsTest {

    private fun stat(pid: Int, comm: String, state: Char, ppid: Int, start: Long): String {
        val middle = (5..21).joinToString(" ") { "0" }
        return "$pid ($comm) $state $ppid $middle $start 0 0"
    }

    @Test
    fun aStatLineGivesStatePpidAndStartTime() {
        assertEquals(ProcStat(42, 'S', 7, 123456), ProcFacts.parseStat(stat(42, "sleep", 'S', 7, 123456)))
    }

    @Test
    fun aCommandNameWithSpacesAndParenthesesIsSkipped() {
        assertEquals(ProcStat(9, 'R', 1, 77), ProcFacts.parseStat(stat(9, "a) b (c", 'R', 1, 77)))
    }

    @Test
    fun aShortOrMalformedLineIsNull() {
        assertNull(ProcFacts.parseStat("42 (sleep) S 7"))
        assertNull(ProcFacts.parseStat("not a stat line"))
        assertNull(ProcFacts.parseStat(stat(42, "x", 'S', 7, 1).replace(" 1 0 0", " x 0 0")))
    }

    @Test
    fun statusGivesTracerAndRealUid() {
        val status = "Name:\tsleep\nUid:\t10267\t10267\t10267\t10267\nTracerPid:\t4321\n"
        assertEquals(4321, ProcFacts.tracerPid(status))
        assertEquals(10267, ProcFacts.uid(status))
        assertNull(ProcFacts.tracerPid("Name:\tsleep\n"))
    }

    @Test
    fun identityComparesTheRecordedStartTime() {
        assertEquals(Identity.SAME, ProcFacts.identity(100, ProcStat(5, 'S', 1, 100)))
        assertEquals(Identity.REUSED, ProcFacts.identity(100, ProcStat(5, 'S', 1, 101)))
        assertEquals(Identity.ZOMBIE, ProcFacts.identity(100, ProcStat(5, 'Z', 1, 100)))
        assertEquals(Identity.GONE, ProcFacts.identity(100, null))
    }
}
