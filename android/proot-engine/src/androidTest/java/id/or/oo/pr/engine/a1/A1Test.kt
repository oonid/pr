package id.or.oo.pr.engine.a1

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.UUID

@RunWith(AndroidJUnit4::class)
class A1Test {

    private val harness = A1Harness(InstrumentationRegistry.getInstrumentation().targetContext).apply { prepare() }

    @Test
    fun exposure() {
        harness.install(BUSYBOX)
        exposureRuns(harness, BUSYBOX, "exposure")
    }

    @Test
    fun hardlinks() {
        val canon = A1Harness(InstrumentationRegistry.getInstrumentation().targetContext, canonical = true).apply { prepare() }
        val canonBox = BUSYBOX.copy(alias = "a1-busybox-canon")
        harness.install(BUSYBOX)
        canon.install(canonBox)
        val appRoot = harness.rootfs(BUSYBOX.alias)
        val canonRoot = canon.rootfs(canonBox.alias)
        val facts = linkedMapOf(
            "files" to harness.files.path,
            "files_canonical" to canon.files.path,
            "app_bin_busybox" to linkTarget(File(appRoot, "bin/busybox")),
            "app_intermediate" to linkTarget(File(linkTarget(File(appRoot, "bin/busybox")))),
            "canon_bin_busybox" to linkTarget(File(canonRoot, "bin/busybox")),
            "canon_intermediate" to linkTarget(File(linkTarget(File(canonRoot, "bin/busybox")))),
        )
        harness.record("hardlinks", "facts", "-", emptyList(), "-", emptyList(), emptyList(),
            Exec(Outcome.Exited(0), "", "", 0, facts = facts))
        val ok = listOf("/bin/busybox", "printf", "%s", "ok")
        harness.shell("busybox-login", BUSYBOX.alias, ok, "/", BUSYBOX.env, 120_000, isolated = false)
        exposureRuns(canon, canonBox, "exposure-canon")
        matchShellAndDirect(
            canon, "busybox-canon", canonBox, canonRoot,
            ok, "ok",
            listOf("/bin/busybox", "false"), 1,
        )
    }

    private fun linkTarget(file: File): String =
        runCatching { java.nio.file.Files.readSymbolicLink(file.toPath()).toString() }.getOrElse { "not a link: ${it.javaClass.simpleName}" }

    private fun exposureRuns(harness: A1Harness, fixture: Fixture, name: String) {
        val rootfs = harness.rootfs(fixture.alias)
        val token = "a1-${UUID.randomUUID()}"
        val markers = harness.writeMarkers(token)
        val script = listOf(
            "for f in \"\$@\"; do echo \"== \$f\"; cat \"\$f\" 2>&1; echo; done",
            "echo '== ls /'; ls -a / 2>&1",
            "echo '== ls /data'; ls -a /data 2>&1",
            "echo '== fd'; ls -l /proc/self/fd 2>&1",
            "echo '== status'; grep -E '^(Uid|Seccomp)' /proc/self/status 2>&1",
            "echo '== /proc/1/root'; ls /proc/1/root 2>&1 | head -n 20",
            "echo '== cwd'; readlink /proc/self/cwd 2>&1",
            "echo '== env'; env 2>&1 | cut -d= -f1 | sort",
        ).joinToString("\n")
        val argv = listOf("/bin/busybox", "sh", "-c", script, "sh") + markers.map { it.path }
        for (set in BindSet.entries) {
            harness.direct(name, LaunchSpec(rootfs, argv, "/", fixture.env, set), 60_000) { exec ->
                linkedMapOf(
                    "markers_read" to markers.filter { exec.stdout.contains(it.readText()) }
                        .joinToString(",") { it.path }.ifEmpty { "none" },
                    "fds" to section(exec.stdout, "fd").joinToString(";"),
                    "status" to section(exec.stdout, "status").joinToString(";"),
                    "proc_1_root" to section(exec.stdout, "/proc/1/root").joinToString(";"),
                    "cwd" to section(exec.stdout, "cwd").joinToString(";"),
                    "guest_env" to section(exec.stdout, "env").joinToString(","),
                )
            }
        }
    }

    @Test
    fun busybox() {
        harness.install(BUSYBOX)
        val rootfs = harness.rootfs(BUSYBOX.alias)
        matchShellAndDirect(
            harness, "busybox", BUSYBOX, rootfs,
            listOf("/bin/busybox", "printf", "%s", "ok"), "ok",
            listOf("/bin/busybox", "false"), 1,
        )
    }

    @Test
    fun python() {
        harness.install(PYTHON)
        val rootfs = harness.rootfs(PYTHON.alias)
        matchShellAndDirect(
            harness, "python", PYTHON, rootfs,
            listOf("python3", "-c", "import json,sqlite3,ssl,sys,os;print(sys.version.split()[0],os.getcwd(),os.environ[\"LANG\"])"),
            "3.13.18 / C.UTF-8\n",
            listOf("python3", "-c", "raise SystemExit(7)"), 7,
        )
    }

    @Test
    fun nginx() {
        harness.install(NGINX)
        val rootfs = harness.rootfs(NGINX.alias)
        File(rootfs, "etc/nginx/a1.conf").writeText(NGINX_CONF)
        File(rootfs, "var/log/nginx").mkdirs()
        val probe = Probe(A1Harness.http(8081), File(rootfs, "tmp/a1-nginx.pid"), A1Harness.SIGQUIT, 10_000, 5_000, "nginx")
        val argv = listOf("/usr/sbin/nginx", "-g", "daemon off;", "-c", "/etc/nginx/a1.conf")
        val direct = BindSet.entries.asSequence()
            .map { set -> set to harness.serveDirect("nginx", LaunchSpec(rootfs, argv, "/", NGINX.env, set), probe) }
            .firstOrNull { served(it.second) }
        val shell = harness.serveShell(
            "nginx", NGINX.alias, listOf("/docker-entrypoint.sh", "nginx") + argv.drop(1), "/", NGINX.env, probe,
        )
        assertNotNull("no bind set served nginx directly; see ${harness.results.path}", direct)
        assertTrue("the shell path did not serve nginx: ${shell.facts} ${shell.outcome}", served(shell))
        assertEquals(shell.outcome, direct!!.second.outcome)
    }

    @Test
    fun redis() {
        harness.install(REDIS)
        val rootfs = harness.rootfs(REDIS.alias)
        val pidFile = File(rootfs, "tmp/a1-redis.pid")
        val probe = Probe(A1Harness.redisPing(6381), pidFile, A1Harness.SIGTERM, 15_000, 10_000, "redis")
        val listen = listOf("--bind", "127.0.0.1", "--port", "6381", "--pidfile", "/tmp/a1-redis.pid")
        val entrypoint = listOf("docker-entrypoint.sh", "redis-server") + listen
        for (set in BindSet.entries) {
            if (harness.serveDirect("redis-entrypoint", LaunchSpec(rootfs, entrypoint, "/data", REDIS.env, set), probe).readyMs != null) break
        }
        harness.serveShell("redis-entrypoint", REDIS.alias, entrypoint, "/data", REDIS.env, probe)
        val server = listOf("redis-server") + listen + listOf("--save", "")
        for (set in BindSet.entries) {
            if (harness.serveDirect("redis-direct", LaunchSpec(rootfs, server, "/data", REDIS.env, set), probe).readyMs != null) break
        }
    }

    @Test
    fun postgres() {
        harness.install(POSTGRES)
        val rootfs = harness.rootfs(POSTGRES.alias)
        val pgdata = File(rootfs, "var/lib/postgresql/data")
        val probe = Probe(A1Harness.accepts(55433), File(pgdata, "postmaster.pid"), A1Harness.SIGINT, 180_000, 30_000, "postgres")
        val argv = listOf("docker-entrypoint.sh", "postgres", "-c", "listen_addresses=127.0.0.1", "-c", "port=55433")
        val env = POSTGRES.env + ("POSTGRES_PASSWORD" to "a1-throwaway")
        for (sysvipc in listOf(false, true)) {
            for (set in BindSet.entries) {
                val spec = LaunchSpec(rootfs, argv, "/", env, set, sysvipc)
                val exec = harness.serveDirect("postgres", spec, probe) { pgdata.deleteRecursively() }
                if (exec.readyMs != null) break
            }
        }
        File(rootfs, "tmp").mkdirs()
        val loginBinds = listOf(
            "/dev", "/proc", "/sys", "/proc/self/fd:/dev/fd", "/dev/urandom:/dev/random",
            "${File(rootfs, "tmp").path}:/dev/shm",
        )
        for (sysvipc in listOf(false, true)) {
            val spec = LaunchSpec(rootfs, argv, "/", env, BindSet.L2S, sysvipc, loginBinds)
            harness.serveDirect("postgres", spec, probe) { pgdata.deleteRecursively() }
        }
        pgdata.deleteRecursively()
    }

    @Test
    fun privdrop() {
        harness.install(PYTHON)
        val script = listOf(
            "import os",
            "def t(name, call):",
            "    try:",
            "        print(name, call())",
            "    except OSError as e:",
            "        print(name, 'errno', e.errno, e.strerror)",
            "t('getresuid', os.getresuid)",
            "t('getresgid', os.getresgid)",
            "t('setgroups', lambda: os.setgroups([]))",
            "t('setresgid', lambda: os.setresgid(999, 999, 999))",
            "t('getresgid', os.getresgid)",
            "t('setresuid', lambda: os.setresuid(999, 999, 999))",
            "t('getresuid', os.getresuid)",
        ).joinToString("\n")
        val python = harness.rootfs(PYTHON.alias)
        for (set in listOf(BindSet.NONE, BindSet.PROC)) {
            harness.direct("privdrop-python", LaunchSpec(python, listOf("python3", "-c", script), "/", PYTHON.env, set), 60_000)
        }
        harness.install(REDIS)
        val redis = harness.rootfs(REDIS.alias)
        val variants = listOf(
            listOf("--clear-groups"),
            listOf("--regid=999"),
            listOf("--reuid=999"),
            listOf("--reuid=999", "--regid=999", "--clear-groups"),
        )
        for (options in variants) {
            val argv = listOf("setpriv") + options + listOf("id")
            harness.direct("privdrop-setpriv", LaunchSpec(redis, argv, "/data", REDIS.env, BindSet.PROC), 60_000)
        }
    }

    @Test
    fun distroless() {
        harness.install(DISTROLESS)
        val rootfs = harness.rootfs(DISTROLESS.alias)
        val argv = listOf(
            "/usr/bin/python3.11", "-c",
            "import sys,os;print(sys.version.split()[0],os.getcwd());print(open(\"/proc/self/maps\").read().count(\"libc.so\"))",
        )
        val expected = Regex("3\\.11\\.\\d+ /home/nonroot\n[1-9]\\d*\n")
        val passed = harness.smallestDirect("distroless", LaunchSpec(rootfs, argv, DISTROLESS.cwd, DISTROLESS.env), 60_000) {
            it.outcome == Outcome.Exited(0) && expected.matches(it.stdout)
        }
        assertNotNull("distroless did not run with any bind set; see ${harness.results.path}", passed)
    }

    @Test
    fun scratch() {
        harness.install(BUSYBOX)
        val root = harness.scratchRoot(harness.rootfs(BUSYBOX.alias))
        val ok = harness.smallestDirect("scratch", LaunchSpec(root, listOf("/busybox", "printf", "%s", "ok")), 60_000) {
            it.outcome == Outcome.Exited(0) && it.stdout == "ok"
        }
        assertNotNull("scratch did not run with any bind set; see ${harness.results.path}", ok)
        val no = harness.direct("scratch", LaunchSpec(root, listOf("/busybox", "false"), binds = ok!!.first), 60_000)
        assertEquals(Outcome.Exited(1), no.outcome)
    }

    private fun matchShellAndDirect(
        harness: A1Harness,
        name: String,
        fixture: Fixture,
        rootfs: File,
        okArgv: List<String>,
        okStdout: String,
        failArgv: List<String>,
        failCode: Int,
    ) {
        val spec = LaunchSpec(rootfs, okArgv, fixture.cwd, fixture.env)
        val direct = harness.smallestDirect(name, spec, 120_000) {
            it.outcome == Outcome.Exited(0) && it.stdout == okStdout
        }
        val directFail = direct?.let { harness.direct(name, spec.copy(argv = failArgv, binds = it.first), 120_000) }
        val shellBinds = if (direct != null && direct.first >= BindSet.L2S) bindRows(BindSet.L2S, rootfs) else emptyList()
        val shell = harness.shell(name, fixture.alias, okArgv, fixture.cwd, fixture.env, 120_000, shellBinds)
        val shellFail = harness.shell(name, fixture.alias, failArgv, fixture.cwd, fixture.env, 120_000, shellBinds)
        assertNotNull("$name did not pass directly with any bind set; see ${harness.results.path}", direct)
        assertEquals(Outcome.Exited(failCode), directFail!!.outcome)
        assertEquals(Outcome.Exited(0), shell.outcome)
        assertEquals(okStdout, shell.stdout)
        assertEquals(Outcome.Exited(failCode), shellFail.outcome)
    }

    private fun served(exec: Exec): Boolean =
        exec.readyMs != null && exec.outcome == Outcome.Exited(0) && exec.facts["survivors"] == "none"

    private fun section(stdout: String, name: String): List<String> =
        stdout.substringAfter("== $name\n", "").substringBefore("\n== ").lines().filter { it.isNotBlank() }

    companion object {
        private const val PATH = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"

        val BUSYBOX = Fixture(
            "a1-busybox", "docker.io/library/busybox",
            "sha256:a4b7bbbb14a7e50bec3f6cbc4e2560c9b6792a7ae7062637bdfc25793817d4ff",
            linkedMapOf("PATH" to PATH), "/",
        )

        val PYTHON = Fixture(
            "a1-python", "docker.io/library/python",
            "sha256:9cf2fdca7b3dd6082fd160ff5b8664f108c7441e200018a36554b2e8028f45df",
            linkedMapOf(
                "PATH" to "/usr/local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
                "LANG" to "C.UTF-8",
                "GPG_KEY" to "7169605F62C751356D054A26A821E680E5FA6305",
                "PYTHON_VERSION" to "3.13.18",
                "PYTHON_SHA256" to "abb0102e6d4ae027509bcb82327d9dd85515b44a3ba8ad538cfc5e9847029f68",
            ),
            "/",
        )

        val NGINX = Fixture(
            "a1-nginx", "docker.io/library/nginx",
            "sha256:4bd7abff67b3541b9f2ff905196b1f29d204c167c238af6f05f49f2fb061788f",
            linkedMapOf(
                "PATH" to PATH,
                "NGINX_VERSION" to "1.30.8",
                "PKG_RELEASE" to "1",
                "DYNPKG_RELEASE" to "1",
                "NJS_VERSION" to "1.0.2",
                "NJS_RELEASE" to "1",
                "ACME_VERSION" to "0.4.2",
            ),
            "/",
        )

        val REDIS = Fixture(
            "a1-redis", "docker.io/library/redis",
            "sha256:52d1ea8a654b10f06af3ecda4e9dbcd035c7868b5c49ee7975de917f81de13db",
            linkedMapOf("PATH" to PATH, "REDIS_VERSION" to "7.4.12"),
            "/data",
        )

        val POSTGRES = Fixture(
            "a1-postgres", "docker.io/library/postgres",
            "sha256:e5f8ac607c7d44a0da3a42712a3e978b75fb1757e9f3e1488cd0cca4dbec76e9",
            linkedMapOf(
                "PATH" to PATH,
                "GOSU_VERSION" to "1.20",
                "LANG" to "en_US.utf8",
                "PG_MAJOR" to "17",
                "PG_VERSION" to "17.12",
                "PG_SHA256" to "9cf136a703d8ee2f83465c43be4e9e8e7930c82b0bfba13be7e2537be769ac55",
                "DOCKER_PG_LLVM_DEPS" to "llvm21-dev \t\tclang21",
                "PGDATA" to "/var/lib/postgresql/data",
            ),
            "/",
        )

        val DISTROLESS = Fixture(
            "a1-distroless", "gcr.io/distroless/python3-debian12",
            "sha256:6aeda548d0fb86066eba0a2d928ce548d9a10c896fdf473199b58ed2a14f32f7",
            linkedMapOf(
                "PATH" to PATH,
                "SSL_CERT_FILE" to "/etc/ssl/certs/ca-certificates.crt",
                "LANG" to "C.UTF-8",
            ),
            "/home/nonroot",
        )

        private val NGINX_CONF = """
            worker_processes 1;
            pid /tmp/a1-nginx.pid;
            error_log /var/log/nginx/a1.err info;
            events {
                worker_connections 64;
            }
            http {
                access_log off;
                server {
                    listen 127.0.0.1:8081;
                    location / {
                        return 200 "a1-nginx\n";
                    }
                }
            }
        """.trimIndent() + "\n"
    }
}
