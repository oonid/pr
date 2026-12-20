package id.or.oo.pr.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ProcessIdentitiesTest {

    private val stat = "4300 (a (b) c) S 2292 4300 4300 0 -1 4194304 0 0 0 0 0 0 0 0 20 0 1 0 81099641 0 0"

    @Test
    fun readsTheStartTimeAfterTheCommandName() {
        assertEquals(81099641L, startTime(stat))
    }

    @Test
    fun aShortOrMalformedStatHasNoStartTime() {
        assertNull(startTime("4300 (sh) S 2292 4300 4300 0 -1 4194304"))
        assertNull(startTime("4300 (sh) S 2292 4300 4300 0 -1 4194304 0 0 0 0 0 0 0 0 20 0 1 0 soon"))
        assertNull(startTime("garbage"))
    }

    @Test
    fun readsTheRealUidFromStatus() {
        assertEquals(10516, realUid("Name:\tsh\nUid:\t10516\t10517\t10518\t10519\nGid:\t1\n"))
        assertNull(realUid("Name:\tsh\n"))
        assertNull(realUid("Uid:\tnobody\n"))
    }

    private val proc = FakeProcFs(childrenFiles = true)

    @Test
    fun theSameLiveProcessIsSeenAsSame() {
        proc.add(10, ppid = 1, start = 500, uid = 10516)
        assertEquals(Seen.SAME, observe(ProcessIdentity(10, 500), 10516, proc))
    }

    @Test
    fun anotherStartTimeIsAReusedPid() {
        proc.add(10, ppid = 1, start = 501, uid = 10516)
        assertEquals(Seen.REUSED, observe(ProcessIdentity(10, 500), 10516, proc))
    }

    @Test
    fun anotherUidIsAReusedPid() {
        proc.add(10, ppid = 1, start = 500, uid = 10999)
        assertEquals(Seen.REUSED, observe(ProcessIdentity(10, 500), 10516, proc))
    }

    @Test
    fun aZombieOrDeadProcessIsNotSame() {
        proc.add(10, ppid = 1, state = 'Z', start = 500, uid = 10516)
        proc.add(11, ppid = 1, state = 'X', start = 600, uid = 10516)
        assertEquals(Seen.ZOMBIE, observe(ProcessIdentity(10, 500), 10516, proc))
        assertEquals(Seen.ZOMBIE, observe(ProcessIdentity(11, 600), 10516, proc))
    }

    @Test
    fun aMissingProcessIsGone() {
        assertEquals(Seen.GONE, observe(ProcessIdentity(10, 500), 10516, proc))
    }

    @Test
    fun anUnreadableProcessIsUnknown() {
        proc.add(10, ppid = 1, start = 500, uid = 10516, statReadable = false)
        proc.add(11, ppid = 1, start = 600, uid = 10516, statusReadable = false)
        assertEquals(Seen.UNKNOWN, observe(ProcessIdentity(10, 500), 10516, proc))
        assertEquals(Seen.UNKNOWN, observe(ProcessIdentity(11, 600), 10516, proc))
    }
}
