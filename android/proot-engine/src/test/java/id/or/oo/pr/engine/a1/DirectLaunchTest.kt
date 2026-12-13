package id.or.oo.pr.engine.a1

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class DirectLaunchTest {

    @get:Rule
    val dir = TemporaryFolder()

    private val host = ProotHostPaths(nativeLibDir = File("/lib"), tmpDir = File("/cache"))

    private fun spec(rootfs: File, binds: BindSet = BindSet.NONE, sysvipc: Boolean = false) = LaunchSpec(
        rootfs = rootfs,
        argv = listOf("/bin/busybox", "printf", "%s", "a b"),
        cwd = "/data",
        env = mapOf("PATH" to "/usr/bin:/bin", "LANG" to "C.UTF-8"),
        binds = binds,
        sysvipc = sysvipc,
    )

    @Test
    fun theArgvHasProotItsOptionsThenTheGuestArgvWhole() {
        assertEquals(
            listOf(
                "/lib/libproot.so",
                "--rootfs=/r",
                "--cwd=/data",
                "--change-id=0:0",
                "--kernel-release=6.17.0-pr",
                "--link2symlink",
                "--kill-on-exit",
                "-L",
                "/bin/busybox", "printf", "%s", "a b",
            ),
            directArgv(spec(File("/r")), host),
        )
    }

    @Test
    fun sysvipcIsPassedOnlyWhenAskedAndBeforeTheGuestArgv() {
        assertFalse("--sysvipc" in directArgv(spec(File("/r")), host))
        val argv = directArgv(spec(File("/r"), BindSet.DEV, sysvipc = true), host)
        assertEquals(listOf("--bind=/dev/urandom:/dev/random", "--sysvipc", "/bin/busybox"), argv.subList(11, 14))
    }

    @Test
    fun bindsComeAfterTheFixedOptions() {
        val argv = directArgv(spec(File("/r"), BindSet.PROC), host)
        assertEquals("-L", argv[7])
        assertEquals("--bind=/dev/null", argv[8])
        assertEquals("--bind=/proc/self/fd:/dev/fd", argv[13])
        assertEquals("/bin/busybox", argv[14])
    }

    @Test
    fun eachBindSetAddsExactlyItsRowsToTheOnesBefore() {
        val r = File("/r")
        assertEquals(emptyList<String>(), bindRows(BindSet.NONE, r))
        assertEquals(emptyList<String>(), bindRows(BindSet.L2S, r))
        assertEquals(
            listOf("/dev/null", "/dev/zero", "/dev/urandom", "/dev/urandom:/dev/random"),
            bindRows(BindSet.DEV, r),
        )
        assertEquals(bindRows(BindSet.DEV, r) + listOf("/proc", "/proc/self/fd:/dev/fd"), bindRows(BindSet.PROC, r))
        assertEquals(bindRows(BindSet.PROC, r) + "/r/tmp:/dev/shm", bindRows(BindSet.TMP, r))
        assertEquals(bindRows(BindSet.TMP, r) + "/sys", bindRows(BindSet.SYS, r))
    }

    @Test
    fun bindSetsAreTriedSmallestFirst() {
        assertEquals(listOf("none", "l2s", "dev", "proc", "tmp", "sys"), BindSet.entries.map { it.label })
    }

    @Test
    fun theEnvIsTheGuestEnvPlusProotsOwnWithoutTheL2sDirWhenItIsMissing() {
        val rootfs = dir.newFolder("rootfs")
        assertEquals(
            mapOf(
                "PATH" to "/usr/bin:/bin",
                "LANG" to "C.UTF-8",
                "PROOT_NO_SECCOMP" to "1",
                "PROOT_LOADER" to "/lib/libproot-loader.so",
                "PROOT_TMP_DIR" to "/cache",
            ),
            directEnv(spec(rootfs), host),
        )
    }

    @Test
    fun theL2sDirIsSetOnlyWhenItIsADirectory() {
        val rootfs = dir.newFolder("rootfs")
        File(rootfs, ".l2s").writeText("")
        assertFalse("PROOT_L2S_DIR" in directEnv(spec(rootfs), host))
        File(rootfs, ".l2s").delete()
        File(rootfs, ".l2s").mkdir()
        assertEquals(File(rootfs, ".l2s").path, directEnv(spec(rootfs), host)["PROOT_L2S_DIR"])
    }

    @Test
    fun prootsOwnValuesWinOverTheGuestEnv() {
        val rootfs = dir.newFolder("rootfs")
        val env = directEnv(spec(rootfs).copy(env = mapOf("PROOT_NO_SECCOMP" to "0", "PROOT_TMP_DIR" to "/x")), host)
        assertEquals("1", env["PROOT_NO_SECCOMP"])
        assertEquals("/cache", env["PROOT_TMP_DIR"])
    }

    @Test
    fun nothingFromTheHostEnvironmentIsCopied() {
        val rootfs = dir.newFolder("rootfs")
        val env = directEnv(spec(rootfs).copy(env = emptyMap()), host)
        assertEquals(setOf("PROOT_NO_SECCOMP", "PROOT_LOADER", "PROOT_TMP_DIR"), env.keys)
    }

    @Test
    fun theL2sSetBindsTheContainersOwnStoreAtItsHostPathWhenItExists() {
        val rootfs = dir.newFolder("rootfs")
        assertEquals(emptyList<String>(), bindRows(BindSet.L2S, rootfs))
        File(rootfs, ".l2s").writeText("")
        assertEquals(emptyList<String>(), bindRows(BindSet.L2S, rootfs))
        File(rootfs, ".l2s").delete()
        File(rootfs, ".l2s").mkdir()
        assertEquals(listOf(File(rootfs, ".l2s").path), bindRows(BindSet.L2S, rootfs))
        assertEquals(listOf(File(rootfs, ".l2s").path, "/dev/null"), bindRows(BindSet.DEV, rootfs).take(2))
    }

    @Test
    fun theStoreIsAlsoBoundUnderTheOtherAppDataSpelling() {
        assertEquals(
            listOf("/data/user/0/p/files/c/rootfs/.l2s", "/data/user/0/p/files/c/rootfs/.l2s:/data/data/p/files/c/rootfs/.l2s"),
            l2sRows("/data/user/0/p/files/c/rootfs/.l2s"),
        )
        assertEquals(
            listOf("/data/data/p/files/c/rootfs/.l2s", "/data/data/p/files/c/rootfs/.l2s:/data/user/0/p/files/c/rootfs/.l2s"),
            l2sRows("/data/data/p/files/c/rootfs/.l2s"),
        )
        assertEquals(listOf("/data/user/10/p/.l2s"), l2sRows("/data/user/10/p/.l2s"))
        assertEquals(listOf("/tmp/r/.l2s"), l2sRows("/tmp/r/.l2s"))
    }

    @Test
    fun extraBindsFollowTheSetsRowsAndPrecedeSysvipc() {
        val argv = directArgv(spec(File("/r"), BindSet.NONE, sysvipc = true).copy(extraBinds = listOf("/dev", "/proc/self/fd:/dev/fd")), host)
        assertEquals(listOf("--bind=/dev", "--bind=/proc/self/fd:/dev/fd", "--sysvipc", "/bin/busybox"), argv.subList(8, 12))
    }

    @Test
    fun theBindLabelNamesTheSetAndAnyExtraBinds() {
        assertEquals("proc", bindLabel(spec(File("/r"), BindSet.PROC)))
        assertEquals("none+/dev,/proc", bindLabel(spec(File("/r")).copy(extraBinds = listOf("/dev", "/proc"))))
    }
}
