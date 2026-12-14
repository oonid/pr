package id.or.oo.pr.engine.m2

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import id.or.oo.pr.engine.a1.A1Harness
import id.or.oo.pr.engine.a1.A1Test
import id.or.oo.pr.engine.a1.Exec
import id.or.oo.pr.engine.a1.Outcome
import id.or.oo.pr.engine.a1.Probe
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.file.Files
import java.nio.file.Paths
import java.util.UUID

@RunWith(AndroidJUnit4::class)
class M2Test {

    private val harness = A1Harness(InstrumentationRegistry.getInstrumentation().targetContext, name = "m2").apply { prepare() }

    private data class Case(
        val name: String,
        val alias: String,
        val options: List<String>,
        val command: List<String>,
        val code: String,
        val exit: Int,
    )

    private fun launchArgs(alias: String, options: List<String>, command: List<String>, plan: Boolean = false): List<String> =
        harness.prCli("launch", alias) + options + (if (plan) listOf("--plan") else emptyList()) +
            (if (command.isEmpty()) emptyList() else listOf("--") + command)

    private fun label(options: List<String>): String = options.joinToString(" ").ifEmpty { "none" }

    private fun launch(
        name: String,
        alias: String,
        options: List<String> = emptyList(),
        command: List<String> = emptyList(),
        timeoutMs: Long = 120_000,
        facts: (Exec) -> Map<String, String> = { emptyMap() },
    ): Exec {
        val argv = launchArgs(alias, options, command)
        val ran = harness.run(argv, harness.prCliEnv(), timeoutMs)
        val left = harness.survivors("libproot")
        left.forEach { android.os.Process.killProcess(it.first) }
        val all = LinkedHashMap(facts(ran))
        all["survivors"] = left.joinToString(";") { "${it.first}:${it.second}" }.ifEmpty { "none" }
        val exec = Exec(ran.outcome, ran.stdout, ran.stderr, ran.durationMs, facts = all)
        harness.record(name, "launch", label(options), argv.drop(1), "-", harness.prCliEnv().keys, emptyList(), exec)
        return exec
    }

    private fun plan(name: String, alias: String, options: List<String> = emptyList(), command: List<String> = emptyList()): JSONObject? {
        val argv = launchArgs(alias, options + "--json", command, plan = true)
        val ran = harness.run(argv, harness.prCliEnv(), 60_000)
        harness.record(name, "plan", label(options), argv.drop(1), "-", harness.prCliEnv().keys, emptyList(), ran)
        return runCatching { JSONObject(ran.stdout.trim()).getJSONObject("plan") }.getOrNull()
    }

    private fun strings(json: JSONObject?, key: String): List<String> {
        val array = json?.optJSONArray(key) ?: return emptyList()
        return (0 until array.length()).map { array.getString(it) }
    }

    @Test
    fun busybox() {
        harness.install(BUSYBOX)
        val ok = launch("busybox", BUSYBOX.alias, command = listOf("printf", "%s", "ok"))
        val no = launch("busybox", BUSYBOX.alias, command = listOf("false"))
        val default = launch("busybox-default", BUSYBOX.alias)
        val planned = plan("busybox-default", BUSYBOX.alias)
        assertEquals(Outcome.Exited(0), ok.outcome)
        assertEquals("ok", ok.stdout)
        assertEquals(Outcome.Exited(1), no.outcome)
        assertEquals(Outcome.Exited(0), default.outcome)
        assertEquals(listOf("sh"), strings(planned, "argv"))
        for (exec in listOf(ok, no, default)) assertEquals("none", exec.facts["survivors"])
    }

    @Test
    fun environment() {
        harness.install(BUSYBOX)
        val options = listOf("--env", "M2_SET=yes", "--env", "M2_EMPTY=", "--env", "LD_LIBRARY_PATH=/m2-lib")
        val planned = plan("environment", BUSYBOX.alias, options, listOf("env"))
        val direct = launch("environment", BUSYBOX.alias, options, listOf("env"))
        val nested = launch("environment-nested", BUSYBOX.alias, options, listOf("sh", "-c", "exec /bin/busybox env"))
        val expected = strings(planned, "env")
        assertTrue(expected.toString(), expected.contains("M2_SET=yes") && expected.contains("M2_EMPTY=") && expected.contains("LD_LIBRARY_PATH=/m2-lib") && expected.contains("PWD=/"))
        assertEquals(Outcome.Exited(0), direct.outcome)
        assertEquals(expected.sorted(), direct.stdout.lines().filter { it.isNotEmpty() }.sorted())
        assertEquals(Outcome.Exited(0), nested.outcome)
        for (exec in listOf(direct, nested)) {
            val keys = exec.stdout.lines().map { it.substringBefore('=') }
            val leaked = keys.filter { it.startsWith("PROOT_") || it.startsWith("APP_") || it.startsWith("ANDROID_") || it == "TMPDIR" }
            assertTrue(exec.stdout, leaked.isEmpty())
        }
    }

    @Test
    fun failures() {
        harness.install(BUSYBOX)
        val rootfs = harness.rootfs(BUSYBOX.alias)
        val dir = File(rootfs, "m2").apply { deleteRecursively(); mkdirs() }
        File(dir, "plain").writeText("#!/bin/sh\n")
        File(dir, "dyn").apply { writeBytes(elf(EM_AARCH64, "/lib/m2-missing.so")); setExecutable(true, false) }
        File(dir, "x86").apply { writeBytes(elf(EM_X86_64, null)); setExecutable(true, false) }
        val store = File(rootfs, "bin").listFiles().orEmpty().asSequence()
            .mapNotNull { runCatching { Files.readSymbolicLink(it.toPath()).toString() }.getOrNull() }
            .first { it.startsWith("/data/") }
        val other = if (store.startsWith("/data/data/")) {
            store.replaceFirst("/data/data/", "/data/user/0/")
        } else {
            store.replaceFirst("/data/user/0/", "/data/data/")
        }
        Files.createSymbolicLink(File(dir, "old").toPath(), Paths.get(other))

        val user = BUSYBOX.copy(alias = "m2-busybox-user")
        harness.install(user)
        val config = File(harness.prefix, "var/lib/pr/containers/${user.alias}/config.json")
        val json = JSONObject(config.readText())
        json.put("config", (json.optJSONObject("config") ?: JSONObject()).put("User", "1000"))
        config.writeText(json.toString())

        val cases = listOf(
            Case("cwd", BUSYBOX.alias, listOf("--cwd", "/none"), listOf("true"), "CWD_NOT_FOUND", 125),
            Case("missing", BUSYBOX.alias, emptyList(), listOf("/bin/none"), "EXECUTABLE_NOT_FOUND", 127),
            Case("not-in-path", BUSYBOX.alias, emptyList(), listOf("m2-none"), "EXECUTABLE_NOT_FOUND", 127),
            Case("plain", BUSYBOX.alias, emptyList(), listOf("/m2/plain"), "NOT_EXECUTABLE", 126),
            Case("interpreter", BUSYBOX.alias, emptyList(), listOf("/m2/dyn"), "INTERPRETER_NOT_FOUND", 127),
            Case("architecture", BUSYBOX.alias, emptyList(), listOf("/m2/x86"), "WRONG_ARCHITECTURE", 126),
            Case("spelling", BUSYBOX.alias, emptyList(), listOf("/m2/old"), "LINK_SPELLING", 127),
            Case("ld-preload", BUSYBOX.alias, listOf("--env", "LD_PRELOAD=/x.so"), listOf("true"), "ENV_RESERVED", 125),
            Case("proot-variable", BUSYBOX.alias, listOf("--env", "PROOT_LOADER=/x"), listOf("true"), "ENV_RESERVED", 125),
            Case("user", user.alias, emptyList(), listOf("true"), "USER_UNSUPPORTED", 125),
            Case("absent", "m2-absent", emptyList(), listOf("true"), "CONTAINER_NOT_FOUND", 125),
        )
        val wrong = cases.mapNotNull { case ->
            val exec = launch("failure-${case.name}", case.alias, case.options, case.command)
            val ok = exec.outcome == Outcome.Exited(case.exit) &&
                exec.stderr.contains("pr-cli: launch: ${case.code}:") &&
                exec.stdout.isEmpty() &&
                exec.facts["survivors"] == "none"
            if (ok) null else "${case.name}: ${exec.outcome} ${exec.stderr.take(300)}"
        }
        val json2 = launch("failure-json", BUSYBOX.alias, listOf("--json"), listOf("/bin/none"))
        val replaced = launch("user-replaced", user.alias, listOf("--user", "root"), listOf("printf", "%s", "root"))
        dir.deleteRecursively()

        assertTrue(wrong.joinToString("\n"), wrong.isEmpty())
        assertEquals("EXECUTABLE_NOT_FOUND", JSONObject(json2.stdout.trim()).getJSONObject("error").getString("code"))
        assertEquals(Outcome.Exited(0), replaced.outcome)
        assertEquals("root", replaced.stdout)
    }

    @Test
    fun exposure() {
        harness.install(BUSYBOX)
        val token = "m2-${UUID.randomUUID()}"
        val markers = harness.writeMarkers(token)
        val script = listOf(
            "for f in \"\$@\"; do echo \"== \$f\"; cat \"\$f\" 2>&1; echo; done",
            "echo '== ls /data'; ls -a /data 2>&1",
            "echo '== /proc/1/root'; ls /proc/1/root 2>&1 | head -n 20",
            "echo '== fd'; ls -l /proc/self/fd 2>&1",
            "echo '== env'; env 2>&1 | cut -d= -f1 | sort",
        ).joinToString("\n")
        val command = listOf("sh", "-c", script, "sh") + markers.map { it.path }
        val kinds = listOf(
            emptyList(), listOf("dev-basic"), listOf("dev"), listOf("proc"), listOf("shm"), listOf("sys"),
            listOf("dev", "proc", "shm", "sys"),
        )
        val wrong = kinds.mapNotNull { kind ->
            val options = kind.flatMap { listOf("--bind", it) }
            val exec = launch("exposure", BUSYBOX.alias, options, command, 60_000) { ran ->
                mapOf("markers_read" to if (ran.stdout.contains(token)) "yes" else "none")
            }
            if (exec.outcome == Outcome.Exited(0) && !exec.stdout.contains(token)) null else "${label(options)}: ${exec.outcome}"
        }
        markers.forEach { it.delete() }
        assertTrue(wrong.joinToString("\n"), wrong.isEmpty())
    }

    @Test
    fun python() {
        harness.install(PYTHON)
        val rootfs = harness.rootfs(PYTHON.alias)
        val check = launch(
            "python", PYTHON.alias,
            command = listOf("python3", "-c", "import json,sqlite3,ssl,sys,os;print(sys.version.split()[0],os.getcwd(),os.environ[\"LANG\"])"),
        )
        val fail = launch("python", PYTHON.alias, command = listOf("python3", "-c", "raise SystemExit(7)"))
        val nested = launch(
            "python-nested", PYTHON.alias,
            command = listOf("python3", "-c", "import subprocess;print(subprocess.run(['sh','-c','echo nested'],capture_output=True,text=True).stdout.strip())"),
        )
        val default = launch("python-default", PYTHON.alias)
        val lib = File(rootfs, "tmp/m2-lib").apply { deleteRecursively(); mkdirs() }
        File(lib, "libc.so.6").writeBytes(ByteArray(0))
        val broken = launch("python-ld-library-path", PYTHON.alias, listOf("--env", "LD_LIBRARY_PATH=/tmp/m2-lib"), listOf("python3", "-c", "pass"))
        val unused = launch("python-ld-library-path", PYTHON.alias, listOf("--env", "LD_LIBRARY_PATH=/tmp/m2-none"), listOf("python3", "-c", "pass"))
        launch(
            "python-ld-library-path-probe", PYTHON.alias,
            listOf("--bind", "proc", "--env", "LD_LIBRARY_PATH=/tmp/m2-lib"),
            listOf("python3", "-c", LOADER_PROBE),
        ) { ran ->
            ran.stdout.lines().filter { it.contains('=') }.associate { it.substringBefore('=') to it.substringAfter('=') }
        }
        lib.deleteRecursively()

        assertEquals(Outcome.Exited(0), check.outcome)
        assertEquals("3.13.18 / C.UTF-8\n", check.stdout)
        assertEquals(Outcome.Exited(7), fail.outcome)
        assertEquals(Outcome.Exited(0), nested.outcome)
        assertEquals("nested\n", nested.stdout)
        assertEquals(Outcome.Exited(0), default.outcome)
        assertTrue("${broken.outcome} ${broken.stderr}", broken.outcome != Outcome.Exited(0) && broken.stderr.contains("libc.so.6"))
        assertEquals(Outcome.Exited(0), unused.outcome)
    }

    @Test
    fun nginx() {
        harness.install(NGINX)
        val rootfs = harness.rootfs(NGINX.alias)
        File(rootfs, "etc/nginx/m2.conf").writeText(NGINX_CONF)
        File(rootfs, "var/log/nginx").mkdirs()
        val command = listOf("nginx", "-g", "daemon off;", "-c", "/etc/nginx/m2.conf")
        val options = listOf("--bind", "dev-basic")
        val planned = plan("nginx", NGINX.alias, options, command)
        val probe = Probe(A1Harness.http(8082), File(rootfs, "tmp/m2-nginx.pid"), A1Harness.SIGQUIT, 10_000, 5_000, "nginx")
        probe.pidFile.delete()
        val argv = launchArgs(NGINX.alias, options, command)
        val exec = harness.serve(harness.start(argv, harness.prCliEnv()), probe)
        harness.record("nginx", "launch", label(options), argv.drop(1), "-", harness.prCliEnv().keys, emptyList(), exec)

        assertEquals("SIGQUIT", planned?.optString("stop_signal"))
        assertEquals(listOf("/docker-entrypoint.sh") + command, strings(planned, "argv"))
        assertTrue("${exec.outcome} ${exec.facts}", exec.readyMs != null && exec.outcome == Outcome.Exited(0) && exec.facts["survivors"] == "none")
    }

    @Test
    fun distroless() {
        harness.install(DISTROLESS)
        val script = "import sys,os;print(sys.version.split()[0],os.getcwd());print(open(\"/proc/self/maps\").read().count(\"libc.so\"))"
        val command = listOf("-c", script)
        val asImage = launch("distroless", DISTROLESS.alias, listOf("--bind", "proc"), command, 60_000)
        val options = listOf("--bind", "proc", "--user", "root")
        val planned = plan("distroless", DISTROLESS.alias, options, command)
        val exec = launch("distroless", DISTROLESS.alias, options, command, 60_000)

        assertEquals(Outcome.Exited(125), asImage.outcome)
        assertTrue(asImage.stderr, asImage.stderr.contains("pr-cli: launch: USER_UNSUPPORTED:"))
        assertNotNull("no plan for distroless; see ${harness.results.path}", planned)
        assertEquals("/home/nonroot", planned!!.getString("cwd"))
        assertEquals(listOf("/usr/bin/python3.11") + command, strings(planned, "argv"))
        assertEquals(Outcome.Exited(0), exec.outcome)
        assertTrue(exec.stdout, Regex("3\\.11\\.\\d+ /home/nonroot\n[1-9]\\d*\n").matches(exec.stdout))
    }

    private fun elf(machine: Int, interpreter: String?): ByteArray {
        val path = interpreter?.let { it.toByteArray() + byteArrayOf(0) }
        val bytes = ByteArray(64 + 56 + (path?.size ?: 0))
        val buffer = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(0, 0x7f.toByte())
        buffer.put(1, 'E'.code.toByte())
        buffer.put(2, 'L'.code.toByte())
        buffer.put(3, 'F'.code.toByte())
        buffer.put(4, 2.toByte())
        buffer.put(5, 1.toByte())
        buffer.put(6, 1.toByte())
        buffer.putShort(16, 2.toShort())
        buffer.putShort(18, machine.toShort())
        buffer.putLong(32, 64L)
        buffer.putShort(54, 56.toShort())
        buffer.putShort(56, (if (path != null) 1 else 0).toShort())
        if (path != null) {
            buffer.putInt(64, 3)
            buffer.putLong(72, 120L)
            buffer.putLong(96, path.size.toLong())
            path.copyInto(bytes, 120)
        }
        return bytes
    }

    companion object {
        private const val EM_AARCH64 = 183
        private const val EM_X86_64 = 62
        private val BUSYBOX = A1Test.BUSYBOX
        private val PYTHON = A1Test.PYTHON
        private val NGINX = A1Test.NGINX
        private val DISTROLESS = A1Test.DISTROLESS

        private val LOADER_PROBE = listOf(
            "import os,struct",
            "a=open('/proc/self/auxv','rb').read()",
            "v=dict(struct.unpack_from('QQ',a,i) for i in range(0,len(a)-15,16))",
            "e=open('/proc/self/environ','rb').read().split(b'\\0')",
            "print('os_environ='+str(os.environ.get('LD_LIBRARY_PATH')))",
            "print('proc_environ='+str([x.decode() for x in e if x.startswith(b'LD_LIBRARY_PATH=')]))",
            "print('at_secure='+str(v.get(23)))",
            "print('libc='+str(sorted({l.split()[-1] for l in open('/proc/self/maps') if 'libc.so' in l})))",
        ).joinToString("\n")

        private val NGINX_CONF = """
            worker_processes 1;
            pid /tmp/m2-nginx.pid;
            error_log /var/log/nginx/m2.err info;
            events {
                worker_connections 64;
            }
            http {
                access_log off;
                server {
                    listen 127.0.0.1:8082;
                    location / {
                        return 200 "m2-nginx\n";
                    }
                }
            }
        """.trimIndent() + "\n"
    }
}
