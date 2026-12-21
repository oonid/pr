package id.or.oo.pr.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class RuntimeStoreTest {

    @get:Rule
    val folder = TemporaryFolder()

    private val root: File by lazy { folder.newFolder("pr-runtime") }
    private val store by lazy { RuntimeStore(root) }

    private fun record(alias: String = "a1-nginx", generation: Long, ended: Boolean = false) = RuntimeRecord(
        alias = alias,
        instance = "%032x".format(generation),
        generation = generation,
        desired = Desired.RUN,
        observation = if (ended) Observation.ENDED else Observation.LIVE,
        outcome = if (ended) Outcome.Exited(0, null) else null,
        bootId = "boot",
        uid = 10516,
        app = ProcessIdentity(4300, 1),
        tracer = null,
        main = null,
        requestedAt = generation,
        endedAt = if (ended) generation + 1 else null,
    )

    @Test
    fun aWrittenRecordIsReadBack() {
        store.write(record(generation = 1))
        assertEquals(listOf(record(generation = 1)), store.records("a1-nginx"))
    }

    @Test
    fun writingAgainReplacesTheRecordAndLeavesNoTemporaryFile() {
        store.write(record(generation = 1))
        store.write(record(generation = 1, ended = true))
        assertEquals(listOf(record(generation = 1, ended = true)), store.records("a1-nginx"))
        assertEquals(listOf("%032x.json".format(1)), File(root, "a1-nginx").list()!!.sorted())
    }

    @Test
    fun recordsAreOrderedByGeneration() {
        listOf(3L, 1L, 2L).forEach { store.write(record(generation = it)) }
        assertEquals(listOf(1L, 2L, 3L), store.records("a1-nginx").map { it.generation })
    }

    @Test
    fun recordsOfOneGenerationFollowTheirRequestTime() {
        listOf(3L, 5L, 1L, 4L, 2L).forEachIndexed { n, requested ->
            store.write(record(generation = 1).copy(instance = "e%031x".format(n), requestedAt = requested))
        }
        assertEquals(listOf(1L, 2L, 3L, 4L, 5L), store.records("a1-nginx").map { it.requestedAt })
    }

    @Test
    fun theNextGenerationFollowsTheHighest() {
        assertEquals(1L, store.nextGeneration("a1-nginx"))
        listOf(2L, 7L).forEach { store.write(record(generation = it)) }
        assertEquals(8L, store.nextGeneration("a1-nginx"))
    }

    @Test
    fun aliasesAreTheDirectoriesWithRecords() {
        store.write(record(alias = "b", generation = 1))
        store.write(record(alias = "a", generation = 1))
        File(root, "empty").mkdirs()
        assertEquals(listOf("a", "b"), store.aliases())
    }

    @Test
    fun aBrokenRecordFileIsSkipped() {
        store.write(record(generation = 1))
        File(root, "a1-nginx/%032x.json".format(9)).writeText("{")
        assertEquals(listOf(1L), store.records("a1-nginx").map { it.generation })
    }

    @Test
    fun aRecordFiledUnderAnotherAliasOrNameIsSkipped() {
        store.write(record(alias = "b", generation = 1))
        File(root, "a").mkdirs()
        File(root, "b/%032x.json".format(1)).copyTo(File(root, "a/%032x.json".format(1)))
        File(root, "b/%032x.json".format(1)).copyTo(File(root, "b/%032x.json".format(2)))
        assertEquals(emptyList<RuntimeRecord>(), store.records("a"))
        assertEquals(listOf(1L), store.records("b").map { it.generation })
    }

    @Test
    fun anUnknownAliasHasNoRecords() {
        assertEquals(emptyList<RuntimeRecord>(), store.records("nothing"))
    }

    @Test
    fun aliasesAndInstancesThatEscapeTheDirectoryAreRefused() {
        for (alias in listOf("", ".", "..", "../x", "a/b", "-a", "a..b", "a b")) {
            assertThrows(IllegalArgumentException::class.java) { store.write(record(alias = alias, generation = 1)) }
            assertThrows(IllegalArgumentException::class.java) { store.records(alias) }
        }
        assertThrows(IllegalArgumentException::class.java) {
            store.write(record(generation = 1).copy(instance = "../../x"))
        }
    }

    @Test
    fun pruningKeepsTheNewestEndedRunsAndEveryUnfinishedOne() {
        (1L..5L).forEach { store.write(record(generation = it, ended = true)) }
        store.write(record(generation = 6))
        (1L..6L).forEach { File(root, "a1-nginx/%032x.log".format(it)).writeText("log") }
        File(root, "a1-nginx/%032x.log.1".format(1)).writeText("old")
        store.prune("a1-nginx")
        assertEquals(listOf(3L, 4L, 5L, 6L), store.records("a1-nginx").map { it.generation })
        assertFalse(File(root, "a1-nginx/%032x.log".format(1)).exists())
        assertFalse(File(root, "a1-nginx/%032x.log.1".format(1)).exists())
        assertFalse(File(root, "a1-nginx/%032x.log".format(2)).exists())
        assertTrue(File(root, "a1-nginx/%032x.log".format(3)).exists())
        assertTrue(File(root, "a1-nginx/%032x.log".format(6)).exists())
    }

    @Test
    fun pruningKeepsTheNewestEndedRunsOfEachRole() {
        (1L..4L).forEach { store.write(record(generation = it, ended = true)) }
        (1..4).forEach { n ->
            store.write(
                record(generation = 4, ended = true).copy(
                    instance = "e%031x".format(n),
                    requestedAt = 100L + n,
                    role = Role.EXEC,
                    mainInstance = "%032x".format(4),
                ),
            )
        }
        store.prune("a1-nginx")
        val kept = store.records("a1-nginx")
        assertEquals(listOf(2L, 3L, 4L), kept.filter { it.role == Role.MAIN }.map { it.generation })
        assertEquals(listOf(102L, 103L, 104L), kept.filter { it.role == Role.EXEC }.map { it.requestedAt }.sorted())
    }
}
