package id.or.oo.pr.session

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test

class RuntimeRecordJsonTest {

    private val live = RuntimeRecord(
        alias = "a1-nginx",
        instance = "0123456789abcdef0123456789abcdef",
        generation = 4,
        desired = Desired.RUN,
        observation = Observation.LIVE,
        outcome = null,
        bootId = "e7426cd3-0000-4000-8000-000000000000",
        uid = 10516,
        app = ProcessIdentity(4300, 81099625),
        tracer = ProcessIdentity(4330, 81099637),
        main = ProcessIdentity(4350, 81099640),
        requestedAt = 1797755992667,
        endedAt = null,
    )

    private fun roundTrip(record: RuntimeRecord) = assertEquals(record, RuntimeRecordJson.decode(RuntimeRecordJson.encode(record)))

    @Test
    fun aLiveRecordSurvivesARoundTrip() = roundTrip(live)

    @Test
    fun everyOutcomeSurvivesARoundTrip() {
        val outcomes = listOf(
            Outcome.Exited(0, null),
            Outcome.Exited(137, 9),
            Outcome.Failed("CONTAINER_NOT_FOUND", "a1-nginx is not installed"),
            Outcome.Stopped,
            Outcome.Killed,
            Outcome.Interrupted(null),
            Outcome.Interrupted(ExitContext.Reboot),
            Outcome.Interrupted(ExitContext.AppExit(4300, 10, 0, "[STOP APP] fully stop by user request", 1797756000000)),
            Outcome.Interrupted(ExitContext.AppExit(4300, 2, 9, null, 1797756000000)),
            Outcome.Unknown,
        )
        for (outcome in outcomes) {
            roundTrip(live.copy(observation = Observation.ENDED, outcome = outcome, endedAt = 1797756000001))
        }
    }

    @Test
    fun aStartingRecordWithoutProcessesOrBootSurvivesARoundTrip() =
        roundTrip(live.copy(observation = Observation.STARTING, tracer = null, main = null, bootId = null))

    @Test
    fun anExecRecordKeepsItsRoleAndMain() {
        val exec = live.copy(instance = "fedcba9876543210fedcba9876543210", role = Role.EXEC, mainInstance = live.instance)
        roundTrip(exec)
        val json = JSONObject(RuntimeRecordJson.encode(exec))
        assertEquals("exec", json.getString("role"))
        assertEquals(live.instance, json.getString("main_instance"))
    }

    @Test
    fun aMainRecordSaysSoAndNamesNoMain() {
        val json = JSONObject(RuntimeRecordJson.encode(live))
        assertEquals("main", json.getString("role"))
        assertFalse(json.has("main_instance"))
    }

    @Test
    fun aRecordWrittenBeforeRolesReadsAsAMain() {
        val json = JSONObject(RuntimeRecordJson.encode(live))
        json.remove("role")
        json.remove("main_instance")
        assertEquals(live, RuntimeRecordJson.decode(json.toString()))
        assertEquals(Role.MAIN, live.role)
        assertNull(live.mainInstance)
    }

    @Test
    fun theSchemaIsWritten() {
        assertEquals(1, JSONObject(RuntimeRecordJson.encode(live)).getInt("schema"))
    }

    @Test
    fun anotherSchemaOrBrokenTextIsNotARecord() {
        val other = JSONObject(RuntimeRecordJson.encode(live)).put("schema", 2).toString()
        assertNull(RuntimeRecordJson.decode(other))
        assertNull(RuntimeRecordJson.decode("{"))
        assertNull(RuntimeRecordJson.decode("{\"schema\":1}"))
        val badState = JSONObject(RuntimeRecordJson.encode(live)).put("observation", "dancing").toString()
        assertNull(RuntimeRecordJson.decode(badState))
    }
}
