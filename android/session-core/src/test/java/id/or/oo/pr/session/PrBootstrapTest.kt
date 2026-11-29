package id.or.oo.pr.session

import android.content.ContextWrapper
import android.content.SharedPreferences
import android.content.pm.ApplicationInfo
import id.or.oo.pr.engine.ProotHost
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.io.IOException

class PrBootstrapTest {

    @get:Rule
    val tmp = TemporaryFolder()

    private fun host(root: File) = object : ProotHost {
        override val prefixDir = File(root, "files/usr")
        override val homeDir = File(root, "files/home")
        override val packageName = "org.example.gateway"
        override val cacheDir = File(root, "cache")
    }

    @Test
    fun createsTheDirectoriesPrCliExpects() {
        val host = host(tmp.root)

        createDirectories(host)

        listOf(
            "files/usr/tmp",
            "files/usr/etc/pr",
            "files/usr/var/lib/pr/installed-rootfs",
            "files/usr/var/lib/pr/dlcache",
            "files/home",
        ).forEach { assertTrue(it, File(tmp.root, it).isDirectory) }
    }

    @Test
    fun keepsWhatIsAlreadyInTheDirectories() {
        val host = host(tmp.root)
        createDirectories(host)
        val kept = File(host.homeDir, ".profile").apply { writeText("mine") }

        createDirectories(host)

        assertEquals("mine", kept.readText())
    }

    @Test(expected = IOException::class)
    fun failsWhenADirectoryCannotBeCreated() {
        val host = host(tmp.root)
        host.prefixDir.mkdirs()
        File(host.prefixDir, "var").writeText("not a directory")

        createDirectories(host)
    }

    private class FakePrefs(private val ints: MutableMap<String, Int>) : SharedPreferences by throwing() {
        override fun getInt(key: String, defValue: Int) = ints[key] ?: defValue

        override fun edit(): SharedPreferences.Editor = object : SharedPreferences.Editor by throwing() {
            override fun putInt(key: String, value: Int) = apply { ints[key] = value }
            override fun putBoolean(key: String, value: Boolean) = this
            override fun apply() = Unit
        }
    }

    private fun context(root: File, stored: Int, ints: MutableMap<String, Int> = mutableMapOf("bootstrap_version" to stored)) = object : ContextWrapper(null) {
        private val prefs = FakePrefs(ints)
        private val info = ApplicationInfo().apply { nativeLibraryDir = File(root, "lib").absolutePath }

        override fun getSharedPreferences(name: String?, mode: Int) = prefs
        override fun getApplicationInfo() = info
    }

    @Test
    fun aLinkErrorOnALaterStartIsReportedNotThrown() {
        val host = host(tmp.root)
        File(tmp.root, "lib").apply { mkdirs() }.let { File(it, "libproot.so").writeText("elf") }
        val bootstrap = PrBootstrap(context(tmp.root, 3), host, 3) { _, link -> throw IOException("no $link") }

        val result = runCatching { bootstrap.run() }

        assertEquals(Result.success(false), result)
    }

    @Test
    fun aLinkErrorOnTheFirstStartIsReportedNotThrown() {
        val host = host(tmp.root)
        File(tmp.root, "lib").apply { mkdirs() }.let { File(it, "libproot.so").writeText("elf") }
        val bootstrap = PrBootstrap(context(tmp.root, 0), host, 3) { _, link -> throw IOException("no $link") }

        val result = runCatching { bootstrap.run() }

        assertEquals(Result.success(false), result)
    }

    @Test
    fun aFailedFirstRunLeavesTheVersionUnwritten() {
        val host = host(tmp.root)
        File(tmp.root, "lib").apply { mkdirs() }.let { File(it, "libproot.so").writeText("elf") }
        val ints = mutableMapOf("bootstrap_version" to 0)
        val bootstrap = PrBootstrap(context(tmp.root, 0, ints), host, 3) { _, link -> throw IOException("no $link") }

        assertEquals(false, bootstrap.run())
        assertEquals(0, ints["bootstrap_version"])
    }

    @Test
    fun aNonLinkErrorOnTheFirstRunIsReportedNotThrown() {
        val host = host(tmp.root)
        File(tmp.root, "lib").apply { mkdirs() }.let { File(it, "libproot.so").writeText("elf") }
        val bootstrap = PrBootstrap(context(tmp.root, 0), host, 3) { _, _ -> throw RuntimeException("boom") }

        assertEquals(Result.success(false), runCatching { bootstrap.run() })
    }

    @Test
    fun reportsTrueWhenTheLinksAreInPlace() {
        val host = host(tmp.root)
        File(tmp.root, "lib").apply { mkdirs() }.let { File(it, "libproot.so").writeText("elf") }
        val bootstrap = PrBootstrap(context(tmp.root, 3), host, 3) { target, link ->
            java.nio.file.Files.createSymbolicLink(java.nio.file.Paths.get(link), java.nio.file.Paths.get(target))
        }

        assertEquals(Result.success(true), runCatching { bootstrap.run() })
    }
}

private inline fun <reified T : Any> throwing(): T = java.lang.reflect.Proxy.newProxyInstance(
    T::class.java.classLoader,
    arrayOf(T::class.java),
) { _, m, _ -> throw UnsupportedOperationException(m.name) } as T
