package id.or.oo.pr.session

import android.app.ActivityManager
import android.content.Context
import android.os.Build
import android.os.Process
import id.or.oo.pr.engine.ProotHost
import java.io.File

object AndroidContainers {

    fun store(context: Context): RuntimeStore = RuntimeStore(File(context.noBackupFilesDir, "pr-runtime"))

    fun supervisor(host: ProotHost, store: RuntimeStore): ContainerSupervisor =
        ContainerSupervisor(
            store,
            PrCliCommand(host),
            prCliSpawner(host),
            SystemProcFs,
            Process::sendSignal,
            self(),
            Process.myUid(),
            { bootId() },
        )

    fun reconciler(context: Context, store: RuntimeStore): Reconciler =
        Reconciler(store, SystemProcFs, self(), Process.myUid(), { bootId() }, { appExits(context) }, System::currentTimeMillis)

    private fun self(): ProcessIdentity {
        val pid = Process.myPid()
        return ProcessIdentity(pid, SystemProcFs.stat(pid)?.let(::startTime) ?: 0L)
    }

    private fun bootId(): String? =
        runCatching { File("/proc/sys/kernel/random/boot_id").readText().trim() }.getOrNull()?.takeIf { it.isNotEmpty() }

    private fun appExits(context: Context): List<ExitContext.AppExit> {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return emptyList()
        val manager = context.getSystemService(ActivityManager::class.java) ?: return emptyList()
        return runCatching { manager.getHistoricalProcessExitReasons(context.packageName, 0, 0) }
            .getOrDefault(emptyList())
            .map { ExitContext.AppExit(it.pid, it.reason, it.status, it.description, it.timestamp) }
    }
}
