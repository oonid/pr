package id.or.oo.pr.engine.c1

import android.app.ActivityManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.Process
import id.or.oo.pr.engine.PtyNative
import id.or.oo.pr.engine.a1.A1Harness
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.ConcurrentHashMap

class Journal(val file: File) {

    @Synchronized
    fun write(event: String, fields: Map<String, Any?> = emptyMap()) {
        val json = JSONObject()
        json.put("event", event)
        for ((key, value) in fields) json.put(key, wrap(value))
        json.put("t", System.currentTimeMillis())
        file.parentFile?.mkdirs()
        file.appendText(json.toString() + "\n")
    }

    private fun wrap(value: Any?): Any = when (value) {
        null -> JSONObject.NULL
        is Map<*, *> -> JSONObject().apply { value.forEach { (k, v) -> put(k.toString(), wrap(v)) } }
        is Collection<*> -> JSONArray().apply { value.forEach { put(wrap(it)) } }
        else -> value
    }

    fun lines(): List<JSONObject> = runCatching { file.readLines() }.getOrDefault(emptyList())
        .mapNotNull { runCatching { JSONObject(it) }.getOrNull() }

    companion object {
        fun of(context: android.content.Context) = Journal(File(context.filesDir, "c1/journal.jsonl"))
    }
}

class ProbeService : Service() {

    private lateinit var harness: A1Harness
    private lateinit var journal: Journal
    private val tracers = ConcurrentHashMap<String, Int>()
    private val myPid = Process.myPid()
    private val startLock = Any()

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        harness = A1Harness(this, name = "c1").apply { prepare() }
        journal = Journal.of(this)
        foreground()
        val self = stat(myPid)
        journal.write(
            "service_created",
            mapOf(
                "service_pid" to myPid,
                "start" to self?.startTicks,
                "uid" to Process.myUid(),
                "boot_id" to bootId(),
                "context" to harness.selinuxContext,
                "seccomp" to harness.seccomp,
            ),
        )
        exitReasons()
        reconcile()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        foreground()
        when (intent?.action) {
            START -> {
                intent.getStringExtra("cycle")?.let { journal.write("cycle", mapOf("label" to it, "service_pid" to myPid)) }
                intent.getStringExtra("scenarios").orEmpty().split(',').map { it.trim() }.filter { it.isNotEmpty() }
                    .forEach { scenario -> Thread { runScenario(scenario) }.start() }
            }
            KILL -> kill(intent.getStringExtra("target").orEmpty())
            SNAPSHOT -> journal.write("snapshot", mapOf("service_pid" to myPid, "processes" to processes()))
            STOP -> {
                journal.write("stop_requested", mapOf("service_pid" to myPid))
                stopSelf()
            }
            else -> journal.write("unknown_action", mapOf("action" to intent?.action))
        }
        return START_NOT_STICKY
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        journal.write("task_removed", mapOf("service_pid" to myPid))
    }

    override fun onDestroy() {
        journal.write("service_destroyed", mapOf("service_pid" to myPid))
        super.onDestroy()
    }

    private fun foreground() {
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(NotificationChannel(CHANNEL, "C1 probe", NotificationManager.IMPORTANCE_LOW))
        val notification = Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_notify_sync)
            .setContentTitle("C1 probe")
            .setOngoing(true)
            .build()
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    private fun runScenario(scenario: String) {
        when (scenario) {
            "nginx" -> {
                val rootfs = harness.rootfs(NGINX)
                File(rootfs, "etc/nginx/c1.conf").writeText(NGINX_CONF)
                File(rootfs, "var/log/nginx").mkdirs()
                launch(
                    "nginx", NGINX,
                    listOf("--bind", "dev-basic", "--", "nginx", "-g", "daemon off;", "-c", "/etc/nginx/c1.conf"),
                    A1Harness.http(PORT),
                )
            }
            "tree" -> launch("tree", BUSYBOX, listOf("--bind", "dev-basic", "--", "sh", "-c", "sleep 3600 & exec sleep 3601"))
            "short" -> launch("short", BUSYBOX, listOf("--", "sh", "-c", "sleep 5; exit 7"))
            "lock" -> {
                Thread { launch("lock", BUSYBOX, listOf("--", "flock", "/tmp/c1.lock", "sleep", "3600")) }.start()
                Thread.sleep(3_000)
                launch("lock-contender", BUSYBOX, LOCK_CHECK)
            }
            "lockcheck" -> launch("lockcheck", BUSYBOX, LOCK_CHECK)
            "pidfd" -> launch("pidfd", PYTHON, listOf("--", "python3", "-c", PIDFD))
            "pty" -> pty()
            else -> journal.write("unknown_scenario", mapOf("scenario" to scenario))
        }
    }

    private fun launch(role: String, alias: String, args: List<String>, ready: (() -> Boolean)? = null) {
        val known = children()
        val (started, pid) = synchronized(startLock) {
            val process = harness.start(harness.prCli("launch", alias, *args.toTypedArray()), harness.prCliEnv())
            process to (pidOf(process.process) ?: (children() - known).singleOrNull())
        }
        record(role, pid, args)
        if (ready != null) {
            val deadline = System.nanoTime() + 15_000_000_000L
            var readyMs: Long? = null
            while (readyMs == null && System.nanoTime() < deadline && started.process.isAlive) {
                if (runCatching(ready).getOrDefault(false)) readyMs = (System.nanoTime() - started.startedAt) / 1_000_000
                else Thread.sleep(200)
            }
            journal.write("ready", mapOf("role" to role, "pid" to pid, "ready_ms" to readyMs))
        }
        val code = started.process.waitFor()
        journal.write(
            "exited",
            mapOf(
                "role" to role,
                "pid" to pid,
                "code" to code,
                "service_pid" to myPid,
                "stdout" to started.out.readText().takeLast(500),
                "stderr" to started.err.readText().takeLast(500),
            ),
        )
        if (pid != null) tracers.remove(role, pid)
    }

    private fun pty() {
        val argv = harness.prCli("launch", BUSYBOX, "--", "sh")
        val env = harness.prCliEnv().flatMap { listOf(it.key, it.value) }.toTypedArray()
        val (fd, pid) = synchronized(startLock) { PtyNative.forkPtyWithPid(argv[0], argv.toTypedArray(), env, 24, 80) }
        if (fd < 0) {
            journal.write("pty_failed", mapOf("fd" to fd))
            return
        }
        record("pty", pid, argv.drop(1))
        val output = StringBuffer()
        val reader = Thread {
            val buffer = ByteArray(4096)
            while (true) {
                val n = PtyNative.read(fd, buffer, 0, buffer.size)
                if (n <= 0) break
                output.append(String(buffer, 0, n))
                if (output.length > 8192) output.delete(0, output.length - 4096)
                if (output.contains(PTY_ANSWER)) {
                    journal.write("pty_answered", mapOf("role" to "pty", "pid" to pid, "service_pid" to myPid))
                    output.setLength(0)
                }
            }
        }.apply { start() }
        Thread {
            Thread.sleep(2_000)
            val question = "echo c1-pty-\$((6*7))\n".toByteArray()
            PtyNative.write(fd, question, 0, question.size)
        }.start()
        val code = PtyNative.waitPidBlocking(pid)
        reader.join(1_000)
        journal.write(
            "exited",
            mapOf("role" to "pty", "pid" to pid, "code" to code, "service_pid" to myPid, "output" to output.toString().takeLast(1000)),
        )
        PtyNative.close(fd)
        tracers.remove("pty", pid)
    }

    private fun record(role: String, pid: Int?, args: List<String>) {
        if (pid != null) tracers[role] = pid
        journal.write(
            "started",
            mapOf("role" to role, "pid" to pid, "start" to pid?.let { stat(it)?.startTicks }, "service_pid" to myPid, "args" to args),
        )
        if (pid == null) return
        Thread {
            Thread.sleep(3_000)
            journal.write(
                "tracees",
                mapOf("role" to role, "tracer" to pid, "service_pid" to myPid, "pids" to tracees(pid).map(::describe)),
            )
        }.start()
    }

    private fun kill(target: String) {
        val kind = target.substringBefore(':')
        val role = target.substringAfter(':')
        val tracer = tracers[role]
        val victim = when {
            tracer == null -> null
            kind == "tracer" -> tracer
            kind == "guest" -> tracees(tracer).let { all -> all.firstOrNull { stat(it)?.ppid != tracer } ?: all.firstOrNull() }
            else -> null
        }
        journal.write(
            "kill",
            mapOf("target" to target, "tracer" to tracer, "pid" to victim, "start" to victim?.let { stat(it)?.startTicks }, "signal" to 9),
        )
        if (victim != null) Process.sendSignal(victim, 9)
    }

    private fun exitReasons() {
        if (Build.VERSION.SDK_INT < 30) return
        val manager = getSystemService(ActivityManager::class.java)
        val reasons = runCatching { manager.getHistoricalProcessExitReasons(packageName, 0, 5) }.getOrDefault(emptyList())
        for (info in reasons) {
            journal.write(
                "exit_info",
                mapOf(
                    "pid" to info.pid,
                    "reason" to info.reason,
                    "status" to info.status,
                    "importance" to info.importance,
                    "description" to info.description,
                    "timestamp" to info.timestamp,
                ),
            )
        }
    }

    private fun reconcile() {
        val earlier = journal.lines().filter { it.optInt("service_pid") != myPid }
        val recorded = linkedMapOf<Int, Pair<String, Long>>()
        for (line in earlier) {
            when (line.optString("event")) {
                "started" -> if (!line.isNull("pid") && !line.isNull("start")) {
                    recorded[line.getInt("pid")] = line.getString("role") to line.getLong("start")
                }
                "tracees" -> {
                    val pids = line.optJSONArray("pids") ?: JSONArray()
                    for (i in 0 until pids.length()) {
                        val entry = pids.getJSONObject(i)
                        if (!entry.isNull("start")) {
                            recorded[entry.getInt("pid")] = "${line.getString("role")}/tracee" to entry.getLong("start")
                        }
                    }
                }
            }
        }
        for ((pid, value) in recorded) {
            val current = stat(pid)
            journal.write(
                "previous",
                mapOf(
                    "role" to value.first,
                    "pid" to pid,
                    "recorded_start" to value.second,
                    "identity" to ProcFacts.identity(value.second, current).name,
                    "cmdline" to cmdline(pid),
                ),
            )
        }
    }

    private fun processes(): List<Map<String, Any?>> = pids().filter { it != myPid }.mapNotNull { pid ->
        val status = read("/proc/$pid/status") ?: return@mapNotNull null
        if (ProcFacts.uid(status) != Process.myUid()) return@mapNotNull null
        describe(pid)
    }

    private fun describe(pid: Int): Map<String, Any?> {
        val stat = stat(pid)
        return mapOf(
            "pid" to pid,
            "ppid" to stat?.ppid,
            "state" to stat?.state?.toString(),
            "start" to stat?.startTicks,
            "tracer" to read("/proc/$pid/status")?.let(ProcFacts::tracerPid),
            "cmdline" to cmdline(pid),
        )
    }

    private fun tracees(tracer: Int): List<Int> =
        pids().filter { pid -> read("/proc/$pid/status")?.let(ProcFacts::tracerPid) == tracer }

    private fun children(): Set<Int> = pids().filter { stat(it)?.ppid == myPid }.toSet()

    private fun pids(): List<Int> = File("/proc").listFiles().orEmpty().mapNotNull { it.name.toIntOrNull() }

    private fun stat(pid: Int): ProcStat? = read("/proc/$pid/stat")?.let(ProcFacts::parseStat)

    private fun cmdline(pid: Int): String? = read("/proc/$pid/cmdline")?.replace('\u0000', ' ')?.trim()?.take(200)

    private fun read(path: String): String? = runCatching { File(path).readText().trim() }.getOrNull()

    private fun bootId(): String = runCatching { File("/proc/sys/kernel/random/boot_id").readText().trim() }
        .getOrElse { "error: ${it.javaClass.simpleName}: ${it.message}" }

    private fun pidOf(process: java.lang.Process): Int? =
        runCatching { (process.javaClass.getMethod("pid").invoke(process) as Long).toInt() }.getOrNull()
            ?: runCatching { process.javaClass.getDeclaredField("pid").apply { isAccessible = true }.getInt(process) }.getOrNull()

    companion object {
        const val START = "id.or.oo.pr.engine.c1.START"
        const val KILL = "id.or.oo.pr.engine.c1.KILL"
        const val SNAPSHOT = "id.or.oo.pr.engine.c1.SNAPSHOT"
        const val STOP = "id.or.oo.pr.engine.c1.STOP"
        private const val CHANNEL = "c1"
        private const val NOTIFICATION_ID = 1
        private const val PORT = 8083
        private const val BUSYBOX = "a1-busybox"
        private const val NGINX = "a1-nginx"
        private const val PYTHON = "a1-python"
        private val LOCK_CHECK = listOf("--", "flock", "-n", "/tmp/c1.lock", "true")
        private const val PTY_ANSWER = "c1-pty-42"
        private const val PIDFD ="import os;fd=os.pidfd_open(os.getpid());os.close(fd);print('pidfd_open ok')"

        private val NGINX_CONF = """
            worker_processes 1;
            pid /tmp/c1-nginx.pid;
            error_log /var/log/nginx/c1.err info;
            events {
                worker_connections 64;
            }
            http {
                access_log off;
                server {
                    listen 127.0.0.1:$PORT;
                    location / {
                        return 200 "c1-nginx\n";
                    }
                }
            }
        """.trimIndent() + "\n"
    }
}
