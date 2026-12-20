package id.or.oo.pr.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class ContainerLogTest {

    @get:Rule
    val folder = TemporaryFolder()

    private fun ContainerLog.write(text: String) = text.toByteArray().let { write(it, 0, it.size) }

    @Test
    fun outputIsWrittenAndItsTailKept() {
        val file = File(folder.root, "a.log")
        val log = ContainerLog(file)
        log.write("hello\nworld\n\n")
        log.close()
        assertEquals("hello\nworld\n\n", file.readText())
        assertEquals("hello\nworld\n\n", log.tail())
        assertEquals("world", log.lastLine())
    }

    @Test
    fun onlyThePartOfTheBufferGivenIsWritten() {
        val file = File(folder.root, "a.log")
        val log = ContainerLog(file)
        log.write("xxabcxx".toByteArray(), 2, 3)
        log.close()
        assertEquals("abc", file.readText())
        assertEquals("abc", log.tail())
    }

    @Test
    fun theLogIsRotatedOnceAtItsLimit() {
        val file = File(folder.root, "a.log")
        val log = ContainerLog(file, limit = 10)
        log.write("aaaaa\n")
        log.write("bbb\n")
        assertEquals("aaaaa\nbbb\n", file.readText())
        log.write("cc\n")
        assertEquals("aaaaa\nbbb\n", File(folder.root, "a.log.1").readText())
        assertEquals("cc\n", file.readText())
        log.write("ddddddddd\n")
        log.close()
        assertEquals("cc\n", File(folder.root, "a.log.1").readText())
        assertEquals("ddddddddd\n", file.readText())
        assertFalse(File(folder.root, "a.log.2").exists())
    }

    @Test
    fun anExistingFileCountsTowardsTheLimit() {
        val file = File(folder.root, "a.log").apply { writeText("1234567\n") }
        val log = ContainerLog(file, limit = 10)
        log.write("abc\n")
        log.close()
        assertEquals("1234567\n", File(folder.root, "a.log.1").readText())
        assertEquals("abc\n", file.readText())
    }

    @Test
    fun aFirstWriteOverTheLimitKeepsThePreviousRotation() {
        val file = File(folder.root, "a.log")
        File(folder.root, "a.log.1").writeText("old\n")
        val log = ContainerLog(file, limit = 10)
        log.write("0123456789ab\n")
        log.close()
        assertEquals("old\n", File(folder.root, "a.log.1").readText())
        assertEquals("0123456789ab\n", file.readText())
    }

    @Test
    fun theTailKeepsTheLastBytes() {
        val log = ContainerLog(File(folder.root, "a.log"), tailLimit = 4)
        log.write("abcdef")
        assertEquals("cdef", log.tail())
        log.close()
    }

    @Test
    fun aFailedWriteIsDroppedAndCounted() {
        val parent = File(folder.root, "file").apply { writeText("") }
        val log = ContainerLog(File(parent, "a.log"))
        log.write("hello\n")
        log.write("again\n")
        assertEquals(12L, log.dropped)
        assertEquals("again", log.lastLine())
        log.close()
    }

    @Test
    fun writesAfterCloseAreIgnored() {
        val file = File(folder.root, "a.log")
        val log = ContainerLog(file)
        log.write("one\n")
        log.close()
        log.write("two\n")
        assertEquals("one\n", file.readText())
        assertEquals("one", log.lastLine())
        assertEquals(0L, log.dropped)
    }
}
