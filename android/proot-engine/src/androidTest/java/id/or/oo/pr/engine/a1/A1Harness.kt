package id.or.oo.pr.engine.a1

import android.content.Context
import android.net.ConnectivityManager
import android.system.Os
import id.or.oo.pr.engine.NetworkDns
import org.json.JSONObject
import java.io.File
import java.net.Inet6Address
import java.net.InetSocketAddress
import java.net.Socket
import java.nio.file.Files
import java.security.MessageDigest
import java.util.concurrent.TimeUnit

data class Fixture(
    val alias: String,
    val reference: String,
    val manifest: String,
    val env: Map<String, String>,
    val cwd: String,
) {
    val pinned: String get() = "$reference@$manifest"
}

class Exec(
    val outcome: Outcome,
    val stdout: String,
    val stderr: String,
    val durationMs: Long,
    val readyMs: Long? = null,
    val facts: Map<String, String> = emptyMap(),
)

class Started(val process: Process, val out: File, val err: File, val startedAt: Long)

class Probe(
    val ready: () -> Boolean,
    val pidFile: File,
    val stopSignal: Int,
    val readyTimeoutMs: Long,
    val stopTimeoutMs: Long,
    val watch: String,
)

class A1Harness(context: Context, val canonical: Boolean = false, name: String = "a1") {

    val files: File = context.filesDir.let { if (canonical) it.canonicalFile else it }
    val cache: File = context.cacheDir.let { if (canonical) it.canonicalFile else it }
    val prefix = File(files, "usr")
    val libDir = File(context.applicationInfo.nativeLibraryDir)
    val proot = ProotHostPaths(libDir, cache)
    val work = File(files, name)
    val results = File(work, "results.jsonl")
    private val connectivity = context.getSystemService(ConnectivityManager::class.java)
    private var runs = 0

    val selinuxContext: String = runCatching { File("/proc/self/attr/current").readText() }
        .getOrDefault("unreadable").trimEnd('\u0000', '\n')
    val seccomp: String = statusField("Seccomp")

    fun prepare() {
        for (dir in listOf("tmp", "etc/pr", "var/lib/pr/installed-rootfs", "var/lib/pr/dlcache")) {
            File(prefix, dir).mkdirs()
        }
        work.mkdirs()
        for (lib in listOf("libproot.so", "libproot-loader.so", "libpr-cli.so")) {
            check(File(libDir, lib).isFile) { "$lib is not in $libDir: is useLegacyPackaging set for the test APK?" }
        }
    }

    fun rootfs(alias: String) = File(prefix, "var/lib/pr/containers/$alias/rootfs")

    fun dnsServers(): List<String> {
        val manager = connectivity ?: return emptyList()
        val network = manager.activeNetwork ?: return emptyList()
        val link = manager.getLinkProperties(network) ?: return emptyList()
        val v6 = link.routes.any { it.destination.prefixLength == 0 && it.destination.address is Inet6Address }
        return NetworkDns.usableServers(link.dnsServers, v6)
    }

    fun prCliEnv(): Map<String, String> = linkedMapOf(
        "APP_PREFIX" to prefix.path,
        "PROOT_TMP_DIR" to cache.path,
        "TMPDIR" to cache.path,
        "APP_DNS_SERVERS" to dnsServers().joinToString(","),
        "PATH" to "${File(prefix, "bin").path}:/system/bin",
    )

    fun prCli(vararg args: String): List<String> = listOf(File(libDir, "libpr-cli.so").path) + args

    fun start(argv: List<String>, env: Map<String, String>): Started {
        val n = ++runs
        val out = File(work, "run-$n.out")
        val err = File(work, "run-$n.err")
        val builder = ProcessBuilder(argv)
            .directory(work)
            .redirectInput(File("/dev/null"))
            .redirectOutput(out)
            .redirectError(err)
        builder.environment().clear()
        builder.environment().putAll(env)
        val startedAt = System.nanoTime()
        return Started(builder.start(), out, err, startedAt)
    }

    fun finish(started: Started, timeoutMs: Long, sentSignal: Int? = null, readyMs: Long? = null, facts: Map<String, String> = emptyMap()): Exec {
        val done = started.process.waitFor(timeoutMs, TimeUnit.MILLISECONDS)
        val outcome = if (done) {
            outcomeOf(started.process.exitValue(), sentSignal)
        } else {
            started.process.destroyForcibly()
            started.process.waitFor()
            Outcome.TimedOut
        }
        val durationMs = (System.nanoTime() - started.startedAt) / 1_000_000
        return Exec(outcome, started.out.readText(), started.err.readText(), durationMs, readyMs, facts)
    }

    fun run(argv: List<String>, env: Map<String, String>, timeoutMs: Long): Exec = finish(start(argv, env), timeoutMs)

    fun record(
        fixture: String,
        path: String,
        binds: String,
        argv: List<String>,
        cwd: String,
        envKeys: Collection<String>,
        options: List<String>,
        exec: Exec,
    ): ResultLine {
        val tail = exec.stderr.takeLast(1024)
        val facts = LinkedHashMap(exec.facts)
        firstError(exec.stdout + "\n" + exec.stderr)?.let { facts["first_error"] = it }
        if (exec.stderr.length > OUTPUT_CAP) facts["stderr_tail"] = tail
        val line = ResultLine(
            fixture = fixture,
            path = path,
            binds = binds,
            argv = argv,
            cwd = cwd,
            envKeys = envKeys.toList(),
            options = options,
            outcome = exec.outcome,
            stdout = exec.stdout,
            stderr = exec.stderr,
            readyMs = exec.readyMs,
            durationMs = exec.durationMs,
            context = selinuxContext,
            seccomp = seccomp,
            facts = facts,
        )
        results.appendText(line.toJson() + "\n")
        return line
    }

    fun install(fixture: Fixture) {
        val inspected = inspect(fixture.alias)
        val state = inspected?.optString("state")
        val digest = inspected?.optJSONObject("provenance")?.optString("manifest_digest")
        if (state == "ready" && digest == fixture.manifest) {
            val exec = Exec(Outcome.Exited(0), "", "", 0, facts = mapOf("skipped" to "ready with the pinned manifest"))
            record(fixture.alias, "install", "-", listOf(fixture.pinned), "-", emptyList(), emptyList(), exec)
            return
        }
        if (state != null && state != "absent") {
            val removed = run(prCli("remove", fixture.alias), prCliEnv(), 5 * 60_000)
            record(fixture.alias, "remove", "-", listOf(fixture.alias), "-", prCliEnv().keys, emptyList(), removed)
        }
        val argv = prCli("install", fixture.pinned, "--override-alias", fixture.alias)
        val exec = run(argv, prCliEnv(), 20 * 60_000)
        record(fixture.alias, "install", "-", argv.drop(1), "-", prCliEnv().keys, emptyList(), exec)
        check(exec.outcome == Outcome.Exited(0)) { "install of ${fixture.alias} failed: ${exec.stderr.takeLast(2000)}" }
        val after = inspect(fixture.alias)
        check(after?.optJSONObject("provenance")?.optString("manifest_digest") == fixture.manifest) {
            "${fixture.alias} is not installed from ${fixture.manifest}: $after"
        }
    }

    private fun inspect(alias: String): JSONObject? {
        val exec = run(prCli("inspect-install", alias, "--json"), prCliEnv(), 60_000)
        return runCatching { JSONObject(exec.stdout.trim()) }.getOrNull()
    }

    fun direct(fixture: String, spec: LaunchSpec, timeoutMs: Long, facts: (Exec) -> Map<String, String> = { emptyMap() }): Exec {
        val ran = run(directArgv(spec, proot), directEnv(spec, proot), timeoutMs)
        val exec = Exec(ran.outcome, ran.stdout, ran.stderr, ran.durationMs, ran.readyMs, facts(ran))
        recordDirect(fixture, spec, exec)
        return exec
    }

    private fun recordDirect(fixture: String, spec: LaunchSpec, exec: Exec) {
        val options = if (spec.sysvipc) listOf("--sysvipc") else emptyList()
        record(fixture, "direct", bindLabel(spec), spec.argv, spec.cwd, directEnv(spec, proot).keys, options, exec)
    }

    fun smallestDirect(fixture: String, spec: LaunchSpec, timeoutMs: Long, passes: (Exec) -> Boolean): Pair<BindSet, Exec>? {
        for (set in BindSet.entries) {
            val exec = direct(fixture, spec.copy(binds = set), timeoutMs)
            if (passes(exec)) return set to exec
        }
        return null
    }

    fun shell(
        fixture: String,
        alias: String,
        argv: List<String>,
        cwd: String,
        env: Map<String, String>,
        timeoutMs: Long,
        binds: List<String> = emptyList(),
        isolated: Boolean = true,
    ): Exec {
        val command = shellCommand(argv, cwd, env)
        val login = prCli("login", alias) + (if (isolated) listOf("--isolated") else emptyList()) + binds.flatMap { listOf("--custom-bind", it) } + listOf("--", command)
        val exec = run(login, prCliEnv(), timeoutMs)
        val withCommand = Exec(exec.outcome, exec.stdout, exec.stderr, exec.durationMs, facts = mapOf("command" to command))
        val base = if (isolated) "login-isolated" else "login"
        val label = if (binds.isEmpty()) base else "$base+" + binds.joinToString(",")
        record(fixture, "shell", label, argv, cwd, env.keys, emptyList(), withCommand)
        return exec
    }

    fun serve(started: Started, probe: Probe): Exec {
        val readyDeadline = System.nanoTime() + probe.readyTimeoutMs * 1_000_000
        var readyMs: Long? = null
        while (System.nanoTime() < readyDeadline && started.process.isAlive) {
            if (runCatching(probe.ready).getOrDefault(false)) {
                readyMs = (System.nanoTime() - started.startedAt) / 1_000_000
                break
            }
            Thread.sleep(200)
        }
        val facts = linkedMapOf<String, String>()
        var sent: Int? = null
        if (started.process.isAlive) {
            val pid = readPid(probe.pidFile)
            facts["pid_file"] = pid?.toString() ?: "missing"
            if (pid != null) {
                android.os.Process.sendSignal(pid, probe.stopSignal)
                sent = probe.stopSignal
                facts["stop_signal"] = probe.stopSignal.toString()
            }
        }
        val exec = finish(started, probe.stopTimeoutMs, sent, readyMs)
        val left = survivors(probe.watch)
        facts["survivors"] = left.joinToString(";") { "${it.first}:${it.second}" }.ifEmpty { "none" }
        left.forEach { android.os.Process.killProcess(it.first) }
        return Exec(exec.outcome, exec.stdout, exec.stderr, exec.durationMs, readyMs, facts)
    }

    fun serveDirect(fixture: String, spec: LaunchSpec, probe: Probe, prepare: () -> Unit = {}): Exec {
        prepare()
        probe.pidFile.delete()
        val exec = serve(start(directArgv(spec, proot), directEnv(spec, proot)), probe)
        recordDirect(fixture, spec, exec)
        return exec
    }

    fun serveShell(fixture: String, alias: String, argv: List<String>, cwd: String, env: Map<String, String>, probe: Probe, prepare: () -> Unit = {}): Exec {
        prepare()
        probe.pidFile.delete()
        val command = shellCommand(argv, cwd, env)
        val exec = serve(start(prCli("login", alias, "--isolated", "--", command), prCliEnv()), probe)
        val facts = LinkedHashMap(exec.facts).apply { put("command", command) }
        record(fixture, "shell", "login-isolated", argv, cwd, env.keys, emptyList(),
            Exec(exec.outcome, exec.stdout, exec.stderr, exec.durationMs, exec.readyMs, facts))
        return exec
    }

    fun survivors(watch: String): List<Pair<Int, String>> {
        val me = android.os.Process.myPid()
        val uid = android.os.Process.myUid()
        return File("/proc").listFiles().orEmpty().mapNotNull { entry ->
            val pid = entry.name.toIntOrNull() ?: return@mapNotNull null
            if (pid == me) return@mapNotNull null
            val owner = runCatching { Os.stat(entry.path).st_uid }.getOrNull() ?: return@mapNotNull null
            if (owner != uid) return@mapNotNull null
            val cmdline = runCatching { File(entry, "cmdline").readText().replace('\u0000', ' ').trim() }.getOrDefault("")
            if (cmdline.contains(watch) || cmdline.contains("libproot")) pid to cmdline.take(200) else null
        }
    }

    fun writeMarkers(token: String): List<File> = listOf(files, cache, prefix).map { dir ->
        File(dir, "a1-marker").apply { writeText(token) }
    }

    fun scratchRoot(busyboxRootfs: File): File {
        val root = File(work, "scratch")
        root.deleteRecursively()
        root.mkdirs()
        val source = scratchSource(busyboxRootfs)
            ?: error("no file in ${busyboxRootfs.path} has SHA-256 $SCRATCH_SHA256")
        val target = File(root, "busybox")
        source.copyTo(target)
        check(target.setExecutable(true, false)) { "cannot make ${target.path} executable" }
        check(sha256(target) == SCRATCH_SHA256) { "${target.path} changed while copying" }
        return root
    }

    private fun scratchSource(rootfs: File): File? {
        val named = listOf("bin/[", "bin/busybox", "bin/sh").map { File(rootfs, it) }
        val linked = File(rootfs, ".l2s").listFiles().orEmpty().toList()
        return (named + linked).asSequence()
            .mapNotNull { resolveIn(rootfs, it) }
            .firstOrNull { it.isFile && it.length() in 500_000L..5_000_000L && sha256(it) == SCRATCH_SHA256 }
    }

    private fun resolveIn(rootfs: File, start: File): File? {
        var file = start
        repeat(8) {
            val path = file.toPath()
            if (!Files.isSymbolicLink(path)) return file
            val target = Files.readSymbolicLink(path).toString()
            file = when {
                target.startsWith(rootfs.path) -> File(target)
                target.startsWith("/") -> File(rootfs, target)
                else -> File(file.parentFile, target)
            }
        }
        return null
    }

    companion object {
        const val SCRATCH_SHA256 = "4153c38e5fae82970d47f082bd2de92cc52339220a601290b415de70e3990db0"
        const val SIGINT = 2
        const val SIGQUIT = 3
        const val SIGTERM = 15

        fun statusField(name: String): String = runCatching {
            File("/proc/self/status").readLines().firstOrNull { it.startsWith("$name:") }
                ?.substringAfter(':')?.trim()
        }.getOrNull() ?: "unreadable"

        fun sha256(file: File): String =
            MessageDigest.getInstance("SHA-256").digest(file.readBytes()).joinToString("") { "%02x".format(it) }

        fun readPid(file: File): Int? = runCatching { file.readLines().first().trim().toInt() }.getOrNull()

        private val ERROR = Regex("error|fail|denied|not permitted|not implemented|no such file|ENOSYS|cannot|can't", RegexOption.IGNORE_CASE)

        fun firstError(text: String): String? = text.lineSequence().firstOrNull { ERROR.containsMatchIn(it) }?.take(300)

        fun http(port: Int): () -> Boolean = {
            Socket().use { socket ->
                socket.connect(InetSocketAddress("127.0.0.1", port), 1000)
                socket.soTimeout = 2000
                socket.getOutputStream().write("GET / HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n".toByteArray())
                val reply = socket.getInputStream().bufferedReader().readLine().orEmpty()
                reply.startsWith("HTTP/1.") && reply.contains(" 200 ")
            }
        }

        fun redisPing(port: Int): () -> Boolean = {
            Socket().use { socket ->
                socket.connect(InetSocketAddress("127.0.0.1", port), 1000)
                socket.soTimeout = 2000
                socket.getOutputStream().write("PING\r\n".toByteArray())
                socket.getInputStream().bufferedReader().readLine() == "+PONG"
            }
        }

        fun accepts(port: Int): () -> Boolean = {
            Socket().use { socket ->
                socket.connect(InetSocketAddress("127.0.0.1", port), 1000)
                true
            }
        }
    }
}
