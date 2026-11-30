package id.or.oo.pr.engine

import android.util.Log
import java.io.File
import kotlin.concurrent.thread

internal fun commandArgs(prefixDir: File, args: List<String>): List<String> =
    listOf(File(prefixDir, "bin/pr-cli").absolutePath) + args

internal fun commandSummary(args: List<String>): String {
    val program = args.firstOrNull()?.substringAfterLast('/') ?: return "no command"
    val subcommand = if (program == "pr-cli") args.getOrNull(1) else null
    val head = listOfNotNull(program, subcommand).joinToString(" ")
    val count = args.size - 1 - (if (subcommand == null) 0 else 1)
    return "$head: $count ${if (count == 1) "argument" else "arguments"}"
}

internal fun loginArgs(prCli: String, distro: String, user: String, isolated: Boolean): Array<String> =
    arrayOf(prCli, "login", distro, "--user", user) + if (isolated) arrayOf("--isolated") else emptyArray()

class ProotLauncher(private val host: ProotHost) {

    companion object {
        private const val TAG = "PR"
    }

    val prefixDir: File
        get() = host.prefixDir

    fun startSession(
        distroName: String,
        user: String = "root",
        isolated: Boolean = false,
        rows: Int = 50,
        cols: Int = 200
    ): Session? {
        val prCli = File(prefixDir, "bin/pr-cli")
        if (!prCli.exists()) {
            Log.e(TAG, "pr-cli not found at $prCli")
            return null
        }

        val envVars = buildEnvVars()
        val args = loginArgs(prCli.absolutePath, distroName, user, isolated)

        val (masterFd, pid) = PtyNative.forkPtyWithPid(args[0], args, envVars, rows, cols)
        if (masterFd < 0) {
            Log.e(TAG, "forkPty failed with fd=$masterFd")
            return null
        }

        Log.i(TAG, "PTY session started for $distroName, masterFd=$masterFd")
        return Session(masterFd, pid)
    }

    /**
     * Start a PTY session with a pre-parsed argument list.
     * The first argument is the program to run.
     */
    fun startCustomSession(
        args: List<String>,
        rows: Int = 24,
        cols: Int = 80,
    ): Session? {
        val envVars = buildEnvVars()
        val (masterFd, pid) = PtyNative.forkPtyWithPid(args[0], args.toTypedArray(), envVars, rows, cols)
        if (masterFd < 0) {
            Log.e(TAG, "forkPty failed with fd=$masterFd for ${commandSummary(args)}")
            return null
        }

        Log.i(TAG, "PTY custom session started: ${commandSummary(args)}, masterFd=$masterFd")
        return Session(masterFd, pid)
    }

    /** Run pr-cli with [args], each passed to it as one argument. */
    fun runCommand(
        args: List<String>,
        rows: Int = 24,
        cols: Int = 80,
    ): Session? = startCustomSession(commandArgs(prefixDir, args), rows, cols)

    private fun buildEnvVars(): Array<String> {
        val binDir = File(prefixDir, "bin")
        val homeDir = host.homeDir
        val prefix = prefixDir.absolutePath

        return arrayOf(
            "APP_PREFIX", prefix,
            "APP_HOME", homeDir.absolutePath,
            "APP_PACKAGE", host.packageName,
            "PATH", "${binDir.absolutePath}:/system/bin:/system/xbin",
            "HOME", homeDir.absolutePath,
            "PROOT_NO_SECCOMP", "1",
            "PROOT_TMP_DIR", host.cacheDir.absolutePath,
            "TERM", "xterm-256color",
            "LANG", "en_US.UTF-8",
            "TMPDIR", host.cacheDir.absolutePath,
            "APP_DNS_SERVERS", host.dnsServers.joinToString(","),
        )
    }

    class Session(val masterFd: Int, val pid: Int = -1) {
        @Volatile
        var closed = false
            private set

        /** Child exit code (128 + signal if killed), set once the child has been reaped. */
        @Volatile
        var exitCode: Int? = null
            private set

        private val lock = Any()
        private var inFlight = 0
        private var wakeFd = -1
        private var wakeFailed = false

        init {
            // Reap the child as soon as it exits, however the session ends; without a waiter it
            // stays a zombie until the app process dies.
            if (pid > 0) {
                thread(isDaemon = true, name = "pty-reaper-$pid") {
                    exitCode = PtyNative.waitPidBlocking(pid)
                }
            }
        }

        fun read(buf: ByteArray, offset: Int = 0, length: Int = buf.size): Int =
            call { PtyNative.read(masterFd, wakeFd, buf, offset, length) }

        fun write(data: ByteArray): Int = call { PtyNative.write(masterFd, wakeFd, data, 0, data.size) }

        fun resize(rows: Int, cols: Int): Int = call { PtyNative.resize(masterFd, rows, cols) }

        /**
         * Close the master; the child gets a hangup, and the reaper collects its exit code.
         * A [read] or [write] in flight returns -1 at once, and the master is closed when the
         * last call in flight returns; every call after this one returns -1.
         */
        fun close() {
            val idle = synchronized(lock) {
                if (closed) return
                closed = true
                if (inFlight > 0) PtyNative.wake(wakeFd)
                inFlight == 0
            }
            if (idle) release()
        }

        private inline fun call(action: () -> Int): Int {
            synchronized(lock) {
                if (closed) return -1
                if (wakeFd < 0) {
                    wakeFd = PtyNative.wakeFd()
                    if (wakeFd < 0 && !wakeFailed) {
                        wakeFailed = true
                        Log.w(TAG, "no eventfd for the pty of pid $pid; close() cannot wake a blocked read or write")
                    }
                }
                inFlight++
            }
            try {
                return action()
            } finally {
                val last = synchronized(lock) { --inFlight == 0 && closed }
                if (last) release()
            }
        }

        private fun release() {
            try {
                PtyNative.close(masterFd)
                if (wakeFd >= 0) PtyNative.close(wakeFd)
            } catch (_: Exception) {}
        }
    }
}
