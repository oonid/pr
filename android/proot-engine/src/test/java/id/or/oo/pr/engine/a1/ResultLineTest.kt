package id.or.oo.pr.engine.a1

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ResultLineTest {

    private val line = ResultLine(
        fixture = "busybox",
        path = "direct",
        binds = "none",
        argv = listOf("/bin/busybox", "printf", "%s", "ok"),
        cwd = "/",
        envKeys = listOf("PATH", "PROOT_LOADER"),
        options = emptyList(),
        outcome = Outcome.Exited(0),
        stdout = "ok",
        stderr = "",
        readyMs = null,
        durationMs = 12,
        context = "u:r:untrusted_app_34:s0:c1,c2",
        seccomp = "2",
        facts = emptyMap(),
    )

    @Test
    fun aLineIsOneJsonObjectWithItsFieldsInOrder() {
        assertEquals(
            "{\"fixture\":\"busybox\",\"path\":\"direct\",\"binds\":\"none\"," +
                "\"argv\":[\"/bin/busybox\",\"printf\",\"%s\",\"ok\"],\"cwd\":\"/\"," +
                "\"env_keys\":[\"PATH\",\"PROOT_LOADER\"],\"options\":[],\"exit\":0," +
                "\"stdout\":\"ok\",\"stderr\":\"\",\"ready_ms\":null,\"duration_ms\":12," +
                "\"context\":\"u:r:untrusted_app_34:s0:c1,c2\",\"seccomp\":\"2\",\"facts\":{}}",
            line.toJson(),
        )
    }

    @Test
    fun stringsAreEscaped() {
        val json = line.copy(stdout = "a\"b\\c\nd\te\r\u0001/", facts = mapOf("k\"" to "v\n")).toJson()
        assertTrue(json, json.contains("\"stdout\":\"a\\\"b\\\\c\\nd\\te\\r\\u0001/\""))
        assertTrue(json, json.contains("\"facts\":{\"k\\\"\":\"v\\n\"}"))
        assertFalse(json.contains('\n'))
    }

    @Test
    fun outputIsCappedAt4KiB() {
        val long = "x".repeat(5000)
        val json = line.copy(stdout = long, stderr = "y".repeat(4096)).toJson()
        assertTrue(json.contains("\"stdout\":\"${"x".repeat(4096)}\""))
        assertTrue(json.contains("\"stderr\":\"${"y".repeat(4096)}\""))
        assertEquals(OUTPUT_CAP, capped("é".repeat(3000)).toByteArray().size)
    }

    @Test
    fun theCapNeverSplitsACharacter() {
        val text = "a" + "é".repeat(3000)
        val cut = capped(text)
        assertTrue(cut.toByteArray().size <= OUTPUT_CAP)
        assertEquals(text.substring(0, cut.length), cut)
        assertEquals(OUTPUT_CAP - 1, cut.toByteArray().size)
    }

    @Test
    fun aSignalIsRecordedApartFromAnExitCode() {
        assertTrue(line.copy(outcome = Outcome.Signalled(3)).toJson().contains("\"signal\":3,"))
        assertFalse(line.copy(outcome = Outcome.Signalled(3)).toJson().contains("\"exit\""))
        assertTrue(line.copy(outcome = Outcome.TimedOut).toJson().contains("\"timeout\":true,"))
        assertTrue(line.copy(outcome = Outcome.Exited(7)).toJson().contains("\"exit\":7,"))
    }

    @Test
    fun aStatusIsASignalOnlyWhenTheHarnessSentThatSignal() {
        assertEquals(Outcome.Signalled(3), outcomeOf(131, sentSignal = 3))
        assertEquals(Outcome.Exited(131), outcomeOf(131, sentSignal = null))
        assertEquals(Outcome.Exited(137), outcomeOf(137, sentSignal = 3))
        assertEquals(Outcome.Exited(0), outcomeOf(0, sentSignal = 3))
    }

    @Test
    fun readinessIsANumberWhenMeasured() {
        assertTrue(line.copy(readyMs = 250).toJson().contains("\"ready_ms\":250,"))
    }
}
