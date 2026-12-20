package id.or.oo.pr.session

import id.or.oo.pr.engine.ProotHost
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Test
import java.io.File

class ContainerSpawnTest {

    @Before
    fun needsShell() {
        assumeTrue(File("/bin/sh").exists())
    }

    private fun sh(script: String) = listOf("/bin/sh", "-c", script)

    @Test
    fun theProgramRunsWithItsEnvironmentAndOneOutputForBothStreams() {
        val process = spawnProcess(sh("echo out \$A; echo err >&2; exit 3"), mapOf("A" to "1"))
        val text = process.output.bufferedReader().readText()
        assertEquals(3, process.waitFor())
        assertEquals("out 1\nerr\n", text)
        assertFalse(process.isAlive())
    }

    @Test
    fun standardInputIsEmpty() {
        val process = spawnProcess(sh("if read x; then echo got; else echo eof; fi"), emptyMap())
        assertEquals("eof\n", process.output.bufferedReader().readText())
        assertEquals(0, process.waitFor())
    }

    @Test
    fun thePidIsTheChilds() {
        val process = spawnProcess(sh("echo \$\$"), emptyMap())
        assertEquals(process.pid.toString(), process.output.bufferedReader().readText().trim())
        process.waitFor()
    }

    @Test
    fun prCliStartsFromThePrefixWithTheCommandEnvironment() {
        val host = object : ProotHost {
            override val prefixDir = File("/data/data/org.example.gateway/files/usr")
            override val homeDir = File("/data/data/org.example.gateway/files/home")
            override val packageName = "org.example.gateway"
            override val cacheDir = File("/data/data/org.example.gateway/cache")
            override val dnsServers = listOf("192.0.2.53")
        }
        var started: Pair<List<String>, Map<String, String>>? = null
        val stub = object : ContainerProcess {
            override val pid = 1
            override val output = "".byteInputStream()
            override fun isAlive() = false
            override fun waitFor() = 0
        }
        val spawn = prCliSpawner(host) { cmd, env ->
            started = cmd to env
            stub
        }
        assertEquals(stub, spawn(listOf("launch", "box", "--json")))
        assertEquals(
            listOf("/data/data/org.example.gateway/files/usr/bin/pr-cli", "launch", "box", "--json") to prCliEnvironment(host),
            started,
        )
        assertEquals("192.0.2.53", prCliEnvironment(host)["APP_DNS_SERVERS"])
    }
}
