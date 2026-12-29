package id.or.oo.pr.session.m3

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.os.Build
import android.os.IBinder
import android.os.Process
import android.system.Os
import id.or.oo.pr.engine.NetworkDns
import id.or.oo.pr.engine.ProotHost
import id.or.oo.pr.session.AndroidContainers
import id.or.oo.pr.session.ContainerProcess
import id.or.oo.pr.session.ContainerSupervisor
import id.or.oo.pr.session.Desired
import id.or.oo.pr.session.Observation
import id.or.oo.pr.session.PrBootstrap
import id.or.oo.pr.session.PrCliCommand
import id.or.oo.pr.session.ProcessIdentity
import id.or.oo.pr.session.RuntimeRecord
import id.or.oo.pr.session.RuntimeRecordJson
import id.or.oo.pr.session.Role
import id.or.oo.pr.session.RuntimeStore
import id.or.oo.pr.session.StartOptions
import id.or.oo.pr.session.StartResult
import id.or.oo.pr.session.SystemProcFs
import id.or.oo.pr.session.prCliSpawner
import id.or.oo.pr.session.realUid
import id.or.oo.pr.session.startTime
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import java.io.File
import java.net.Inet6Address
import java.net.InetSocketAddress
import java.net.Socket
import java.util.UUID
import java.util.concurrent.Executors
import kotlin.concurrent.thread

class HarnessHost(context: Context) : ProotHost {
    private val connectivity = context.getSystemService(ConnectivityManager::class.java)
    override val prefixDir: File = File(context.filesDir, "usr")
    override val homeDir: File = File(context.filesDir, "home")
    override val packageName: String = context.packageName
    override val cacheDir: File = context.cacheDir
    override val dnsServers: List<String>
        get() {
            val network = connectivity?.activeNetwork ?: return emptyList()
            val link = connectivity.getLinkProperties(network) ?: return emptyList()
            val v6 = link.routes.any { it.destination.prefixLength == 0 && it.destination.address is Inet6Address }
            return NetworkDns.usableServers(link.dnsServers, v6)
        }

    fun rootfs(alias: String) = File(prefixDir, "var/lib/pr/containers/$alias/rootfs")
}

class HarnessService : Service() {

    private class Scenario(val name: String, val alias: String, val options: StartOptions, val prepare: (File) -> Unit = {})

    private lateinit var host: HarnessHost
    private lateinit var journal: Journal
    private lateinit var store: RuntimeStore
    private lateinit var supervisor: ContainerSupervisor
    private val worker = Executors.newSingleThreadExecutor()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    @Volatile private var login: ContainerProcess? = null
    private val myPid = Process.myPid()

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        foreground()
        host = HarnessHost(this)
        journal = Journal.of(this)
        val bootstrapped = PrBootstrap(this, host, BOOTSTRAP_VERSION).run()
        store = AndroidContainers.store(this)
        supervisor = AndroidContainers.supervisor(host, store)
        journal.write(
            "service_created",
            mapOf("pid" to myPid, "start" to startOf(myPid), "uid" to Process.myUid(), "boot_id" to bootId(), "bootstrapped" to bootstrapped),
        )
        worker.execute { guarded("reconcile") { reconcile("service_created") } }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        foreground()
        val action = intent?.action?.removePrefix("$ACTION_PREFIX.")
        val scenario = intent?.getStringExtra("scenario")
        val grace = intent?.getLongExtra("grace", -1L)?.takeIf { it >= 0 }
        val exec = intent?.getStringExtra("exec")
        journal.write("action", mapOf("action" to action, "scenario" to scenario, "grace" to grace, "exec" to exec, "pid" to myPid))
        worker.execute { guarded(action) { act(action, scenario, grace, exec) } }
        return START_NOT_STICKY
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        journal.write("task_removed", mapOf("pid" to myPid))
    }

    override fun onDestroy() {
        journal.write("service_destroyed", mapOf("pid" to myPid))
        super.onDestroy()
    }

    private fun guarded(action: String?, block: () -> Unit) {
        runCatching(block).onFailure { journal.write("action_failed", mapOf("action" to action, "error" to it.toString())) }
    }

    private fun act(action: String?, name: String?, grace: Long?, exec: String?) {
        when (action) {
            "INSTALL" -> install()
            "START" -> start(scenario(name))
            "STOP" -> stop(scenario(name), grace)
            "STATUS" -> SCENARIOS.values.forEach { status(it) }
            "KILL_TRACER" -> killTracer(scenario(name))
            "SEED" -> seed(scenario(name))
            "RECONCILE" -> reconcile("requested")
            "EXEC" -> exec(scenario(name), exec)
            "REMOVE" -> remove(scenario(name).alias)
            "KILL_REMOVE" -> killThenRemove(scenario(name))
            "LOGIN" -> login()
            "LOGIN_END" -> loginEnd()
            "INSTALL_RACE" -> installRace()
            else -> journal.write("unknown_action", mapOf("action" to action))
        }
    }

    private fun scenario(name: String?): Scenario = SCENARIOS[name] ?: error("unknown scenario: $name")

    private fun install() {
        for ((alias, pinned) in FIXTURES) {
            if (host.rootfs(alias).isDirectory) {
                journal.write("installed", mapOf("alias" to alias, "skipped" to true))
                continue
            }
            val lines = ArrayList<String>()
            val began = System.nanoTime()
            val code = runBlocking { PrCliCommand(host).run(listOf("install", pinned, "--override-alias", alias)) { lines += it } }
            journal.write("installed", mapOf("alias" to alias, "code" to code, "ms" to elapsed(began), "tail" to lines.takeLast(10)))
        }
    }

    private fun start(s: Scenario) {
        host.rootfs(s.alias).takeIf { it.isDirectory }?.let(s.prepare)
        val before = processes()
        val began = System.nanoTime()
        val result = runBlocking { supervisor.start(s.alias, s.options) }
        journal.write("start", mapOf("scenario" to s.name, "alias" to s.alias, "result" to result.toString(), "ms" to elapsed(began), "processes_before" to before.size))
        if (s.name == "nginx") {
            val ready = waitFor(15_000) { http() != null }
            journal.write("nginx_ready", mapOf("ready_ms" to ready, "answer" to http()))
        }
        if (s.name == "short") waitFor(10_000) { supervisor.status(s.alias).record?.observation == Observation.ENDED }
        status(s)
    }

    private fun stop(s: Scenario, grace: Long?) {
        val began = System.nanoTime()
        val result = runBlocking { supervisor.stop(s.alias, grace) }
        journal.write("stop", mapOf("scenario" to s.name, "result" to result.toString(), "ms" to elapsed(began)))
        Thread.sleep(500)
        status(s)
    }

    private fun killTracer(s: Scenario) {
        val tracer = supervisor.status(s.alias).record?.tracer ?: error("${s.alias} has no tracer")
        val tracees = processes().filter { it["tracer"] == tracer.pid.toString() }.map { it["pid"] as Int }
        journal.write("kill_tracer", mapOf("scenario" to s.name, "tracer" to tracer.pid, "tracees" to tracees))
        Process.sendSignal(tracer.pid, 9)
        val began = System.nanoTime()
        val goneMs = waitFor(2_000) { processes().none { (it["pid"] as Int) in tracees && it["state"]?.toString()?.startsWith("Z") == false } }
        journal.write("tracees_after_kill", mapOf("scenario" to s.name, "gone_ms" to goneMs, "left" to processes().filter { (it["pid"] as Int) in tracees }))
        waitFor(5_000) { supervisor.status(s.alias).record?.observation == Observation.ENDED }
        journal.write("kill_tracer_done", mapOf("ms" to elapsed(began)))
        status(s)
    }

    private fun seed(s: Scenario) {
        val live = supervisor.status(s.alias).record ?: error("${s.alias} has no record")
        val self = ProcessIdentity(myPid, startOf(myPid) ?: 0L)
        val seeded = RuntimeRecord(
            SEED_ALIAS, UUID.randomUUID().toString().replace("-", ""), store.nextGeneration(SEED_ALIAS),
            Desired.RUN, Observation.LIVE, null, bootId(), Process.myUid(),
            self.copy(start = self.start + 1),
            live.tracer?.let { it.copy(start = it.start + 1) },
            live.main?.let { it.copy(start = it.start + 1) },
            System.currentTimeMillis(), null,
        )
        store.write(seeded)
        journal.write("seeded", mapOf("record" to JSONObject(RuntimeRecordJson.encode(seeded))))
        reconcile("seeded")
        status(s)
    }

    private fun exec(s: Scenario, name: String?) {
        val argv = EXECS[name] ?: error("unknown exec: $name")
        val before = store.records(s.alias).map { it.instance }.toSet()
        val began = System.nanoTime()
        val job = scope.launch {
            val result = runCatching { supervisor.exec(s.alias, argv) }.getOrElse { it.toString() }
            journal.write("exec", mapOf("scenario" to s.name, "exec" to name, "result" to result.toString(), "ms" to elapsed(began)))
            status(s)
        }
        fun record() = store.records(s.alias).lastOrNull { it.role == Role.EXEC && it.instance !in before }
        val seen = waitFor(10_000) { job.isCompleted || record()?.let { it.observation != Observation.STARTING } == true }
        val record = record()
        journal.write(
            "exec_started",
            mapOf(
                "scenario" to s.name,
                "exec" to name,
                "seen_ms" to seen,
                "record" to record?.let { JSONObject(RuntimeRecordJson.encode(it)) },
                "exec_fds" to record?.tracer?.let { containerFds(it.pid) },
                "processes" to processes(),
            ),
        )
    }

    private fun remove(alias: String): Int {
        val lines = ArrayList<String>()
        val began = System.nanoTime()
        val code = runBlocking { PrCliCommand(host).run(listOf("remove", alias)) { lines += it } }
        journal.write(
            "remove",
            mapOf(
                "alias" to alias,
                "code" to code,
                "ms" to elapsed(began),
                "tail" to lines.takeLast(10),
                "installed" to host.rootfs(alias).isDirectory,
                "nginx" to if (alias == NGINX) http() else null,
            ),
        )
        return code
    }

    private fun killThenRemove(s: Scenario) {
        val tracer = supervisor.status(s.alias).record?.tracer ?: error("${s.alias} has no tracer")
        Process.sendSignal(tracer.pid, 9)
        val killed = System.nanoTime()
        val attempts = ArrayList<Map<String, Any?>>()
        var code: Int
        do {
            val lines = ArrayList<String>()
            code = runBlocking { PrCliCommand(host).run(listOf("remove", s.alias)) { lines += it } }
            attempts += mapOf("ms" to elapsed(killed), "code" to code, "tail" to lines.takeLast(3))
            if (code != 0) Thread.sleep(200)
        } while (code != 0 && elapsed(killed) < 5_000)
        journal.write(
            "kill_remove",
            mapOf(
                "scenario" to s.name,
                "tracer" to tracer.pid,
                "attempts" to attempts,
                "removed_ms" to if (code == 0) attempts.last()["ms"] else null,
                "installed" to host.rootfs(s.alias).isDirectory,
            ),
        )
        waitFor(5_000) { supervisor.status(s.alias).record?.observation == Observation.ENDED }
        status(s)
    }

    private fun login() {
        check(login == null) { "a login is already held" }
        val process = prCliSpawner(host)(listOf("login", BUSYBOX, "--", "sleep", "600"))
        login = process
        thread(isDaemon = true, name = "m3b-login") {
            runCatching {
                process.output.use { input ->
                    val buffer = ByteArray(4096)
                    while (input.read(buffer) >= 0) {
                        continue
                    }
                }
            }
        }
        val held = waitFor(10_000) { processes().any { it["ppid"] == process.pid.toString() } }
        val guests = processes().filter { it["ppid"] == process.pid.toString() }.map { it["pid"] as Int }
        journal.write(
            "login",
            mapOf(
                "pid" to process.pid,
                "held_ms" to held,
                "tracer_fds" to containerFds(process.pid),
                "guest_fds" to guests.associate { it.toString() to containerFds(it) },
                "processes" to processes(),
            ),
        )
    }

    private fun loginEnd() {
        val process = login ?: error("no login is held")
        Process.sendSignal(process.pid, 9)
        val code = runCatching { process.waitFor() }.getOrNull()
        login = null
        Thread.sleep(500)
        journal.write("login_ended", mapOf("pid" to process.pid, "code" to code, "processes" to processes()))
    }

    private fun installRace() {
        val containers = File(host.prefixDir, "var/lib/pr/containers")
        val lines = ArrayList<String>()
        val install = scope.async {
            PrCliCommand(host).run(listOf("install", FIXTURES.getValue(NGINX), "--override-alias", RACE)) { synchronized(lines) { lines += it } }
        }
        val marker = File(containers, ".$RACE.pr-cli-installing")
        val seen = waitFor(120_000) { marker.exists() || File(containers, RACE).exists() }
        val options = StartOptions(args = listOf("nginx", "-v"))
        val attempts = ArrayList<Triple<Boolean, StartResult, Boolean>>()
        while (!install.isCompleted && attempts.size < MAX_RACE_STARTS) {
            val before = marker.exists()
            val result = runBlocking { supervisor.start(RACE, options) }
            attempts += Triple(before, result, marker.exists())
            Thread.sleep(200)
        }
        val code = runBlocking { install.await() }
        val after = runBlocking { supervisor.start(RACE, options) }
        waitFor(10_000) { supervisor.status(RACE).record?.observation == Observation.ENDED }
        val record = supervisor.status(RACE).record
        val started = attempts.filter { it.second is StartResult.Started }
        val records = store.records(RACE).associateBy { it.instance }
        journal.write(
            "install_race",
            mapOf(
                "seen_ms" to seen,
                "starts" to attempts.map { it.second.toString() },
                "markers" to attempts.map { listOf(it.first, it.third) },
                "started_during_install" to started.count { it.third },
                "started_at_finish" to started.count { it.first && !it.third },
                "started_after_finish" to started.count { !it.first },
                "started_records" to started.mapNotNull { records[(it.second as StartResult.Started).instance] }
                    .map { JSONObject(RuntimeRecordJson.encode(it)) },
                "install_code" to code,
                "install_tail" to synchronized(lines) { lines.takeLast(5) },
                "after" to after.toString(),
                "after_started" to (after is StartResult.Started),
                "after_record" to record?.let { JSONObject(RuntimeRecordJson.encode(it)) },
            ),
        )
        remove(RACE)
    }

    private fun containerFds(pid: Int): List<String> = File("/proc/$pid/fd").listFiles().orEmpty().mapNotNull { fd ->
        runCatching { "${fd.name} -> ${Os.readlink(fd.path)}" }.getOrNull()
    }.filter { "/var/lib/pr/containers/" in it }

    private fun reconcile(label: String) {
        val results = AndroidContainers.reconciler(this, store).reconcile()
        journal.write(
            "reconciled",
            mapOf(
                "label" to label,
                "results" to results.map { mapOf("kind" to it.javaClass.simpleName, "record" to JSONObject(RuntimeRecordJson.encode(it.record))) },
            ),
        )
    }

    private fun status(s: Scenario) {
        val status = supervisor.status(s.alias)
        journal.write(
            "status",
            mapOf(
                "scenario" to s.name,
                "alias" to s.alias,
                "record" to status.record?.let { JSONObject(RuntimeRecordJson.encode(it)) },
                "log" to status.log.takeLast(LOG_TAIL),
                "nginx" to if (s.name == "nginx") http() else null,
                "running" to supervisor.running.value,
                "processes" to processes(),
            ),
        )
    }

    private fun processes(): List<Map<String, Any?>> = SystemProcFs.pids().filter { it != myPid }.mapNotNull { pid ->
        val status = SystemProcFs.status(pid) ?: return@mapNotNull null
        if (realUid(status) != Process.myUid()) return@mapNotNull null
        fun field(name: String) = status.lineSequence().firstOrNull { it.startsWith("$name:") }?.substringAfter(':')?.trim()
        mapOf(
            "pid" to pid,
            "name" to field("Name"),
            "state" to field("State"),
            "ppid" to field("PPid"),
            "tracer" to field("TracerPid"),
            "start" to startOf(pid),
        )
    }

    private fun startOf(pid: Int): Long? = SystemProcFs.stat(pid)?.let(::startTime)

    private fun bootId(): String? = runCatching { File("/proc/sys/kernel/random/boot_id").readText().trim() }.getOrNull()

    private fun http(): String? = runCatching {
        Socket().use { socket ->
            socket.connect(InetSocketAddress("127.0.0.1", PORT), 1_000)
            socket.soTimeout = 2_000
            socket.getOutputStream().write("GET / HTTP/1.0\r\nHost: localhost\r\n\r\n".toByteArray())
            socket.getInputStream().bufferedReader().readText().lineSequence().lastOrNull { it.isNotBlank() }
        }
    }.getOrNull()

    private fun waitFor(timeoutMs: Long, check: () -> Boolean): Long? {
        val began = System.nanoTime()
        while (elapsed(began) < timeoutMs) {
            if (runCatching(check).getOrDefault(false)) return elapsed(began)
            Thread.sleep(POLL_MS)
        }
        return null
    }

    private fun elapsed(began: Long): Long = (System.nanoTime() - began) / 1_000_000

    private fun foreground() {
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(NotificationChannel(CHANNEL, "M3a harness", NotificationManager.IMPORTANCE_LOW))
        val notification = Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_notify_sync)
            .setContentTitle("M3a harness")
            .setOngoing(true)
            .build()
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    companion object {
        const val ACTION_PREFIX = "id.or.oo.pr.session.m3"
        private const val CHANNEL = "m3"
        private const val NOTIFICATION_ID = 1
        private const val BOOTSTRAP_VERSION = 1
        private const val PORT = 8084
        private const val POLL_MS = 100L
        private const val LOG_TAIL = 1500
        private const val BUSYBOX = "a1-busybox"
        private const val NGINX = "a1-nginx"
        private const val SEED_ALIAS = "m3-seed"
        private const val RACE = "m3b-race"
        private const val MAX_RACE_STARTS = 100

        private val EXECS = mapOf(
            "test" to listOf("nginx", "-t", "-c", "/etc/nginx/m3.conf"),
            "sleep" to listOf("sleep", "3600"),
        )

        private val FIXTURES = linkedMapOf(
            BUSYBOX to "docker.io/library/busybox@sha256:a4b7bbbb14a7e50bec3f6cbc4e2560c9b6792a7ae7062637bdfc25793817d4ff",
            NGINX to "docker.io/library/nginx@sha256:4bd7abff67b3541b9f2ff905196b1f29d204c167c238af6f05f49f2fb061788f",
        )

        private val NGINX_CONF = """
            worker_processes 1;
            pid /tmp/m3-nginx.pid;
            error_log /var/log/nginx/m3.err info;
            events {
                worker_connections 64;
            }
            http {
                access_log off;
                server {
                    listen 127.0.0.1:$PORT;
                    location / {
                        return 200 "m3-nginx\n";
                    }
                }
            }
        """.trimIndent() + "\n"

        private val SCENARIOS = listOf(
            Scenario(
                "nginx", NGINX,
                StartOptions(args = listOf("nginx", "-g", "daemon off;", "-c", "/etc/nginx/m3.conf")),
            ) { rootfs ->
                File(rootfs, "etc/nginx/m3.conf").writeText(NGINX_CONF)
                File(rootfs, "var/log/nginx").mkdirs()
            },
            Scenario("short", BUSYBOX, StartOptions(args = listOf("sh", "-c", "echo m3-short-output; exit 7"))),
            Scenario(
                "stubborn", BUSYBOX,
                StartOptions(args = listOf("sh", "-c", "trap '' TERM; echo m3-stubborn-ready; sleep 3600"), graceMs = 2_000),
            ),
            Scenario("brief", BUSYBOX, StartOptions(args = listOf("sh", "-c", "echo m3b-brief; sleep 8; exit 3"))),
            Scenario("missing", "m3-absent", StartOptions()),
        ).associateBy { it.name }
    }
}
