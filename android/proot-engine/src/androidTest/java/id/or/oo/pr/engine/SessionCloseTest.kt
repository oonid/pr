package id.or.oo.pr.engine

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

@RunWith(AndroidJUnit4::class)
class SessionCloseTest {

    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private val launcher = ProotLauncher(object : ProotHost {
        override val prefixDir: File = context.filesDir
        override val homeDir: File = context.filesDir
        override val packageName: String = context.packageName
        override val cacheDir: File = context.cacheDir
    })
    private val started = mutableListOf<ProotLauncher.Session>()

    @After
    fun killLeftovers() {
        started.filter { it.exitCode == null && it.pid > 0 }.forEach { android.os.Process.killProcess(it.pid) }
        started.forEach { it.close() }
    }

    private fun start(vararg args: String): ProotLauncher.Session {
        val session = launcher.startCustomSession(args.toList())
        assertNotNull("the session did not start", session)
        started += session!!
        return session
    }

    private fun awaitExit(session: ProotLauncher.Session, ms: Long): Int? {
        val deadline = System.currentTimeMillis() + ms
        while (session.exitCode == null && System.currentTimeMillis() < deadline) Thread.sleep(20)
        return session.exitCode
    }

    private fun drainUntilBlocked(session: ProotLauncher.Session, result: AtomicInteger, done: CountDownLatch) {
        val reading = CountDownLatch(1)
        thread(isDaemon = true, name = "close-test-reader") {
            val buf = ByteArray(1024)
            var n: Int
            do {
                reading.countDown()
                n = session.read(buf)
            } while (n >= 0)
            result.set(n)
            done.countDown()
        }
        assertTrue(reading.await(2, TimeUnit.SECONDS))
        Thread.sleep(500)
    }

    @Test
    fun closeWithAReaderBlockedEndsTheChild() {
        val session = start("/system/bin/sh")
        val result = AtomicInteger(Int.MIN_VALUE)
        val returned = CountDownLatch(1)
        drainUntilBlocked(session, result, returned)
        assertEquals("the reader returned before close", 1L, returned.count)

        session.close()

        assertTrue("the reader is still blocked 2 s after close", returned.await(2, TimeUnit.SECONDS))
        assertEquals(-1, result.get())
        assertNotNull("the child is still running 5 s after close", awaitExit(session, 5_000))
    }

    @Test
    fun closeWithAWriterBlockedEndsTheChild() {
        val session = start("/system/bin/sh", "-c", "echo ready; sleep 60")
        val ready = ByteArray(64)
        val deadline = System.currentTimeMillis() + 5_000
        val seen = StringBuilder()
        while (!seen.contains("ready") && System.currentTimeMillis() < deadline) {
            val n = session.read(ready)
            if (n < 0) break
            seen.append(String(ready, 0, n))
        }
        assertTrue("no ready: $seen", seen.contains("ready"))
        val result = AtomicInteger(Int.MIN_VALUE)
        val returned = CountDownLatch(1)
        thread(isDaemon = true, name = "close-test-writer") {
            result.set(session.write(ByteArray(1 shl 20) { if (it % 2 == 0) 'x'.code.toByte() else '\n'.code.toByte() }))
            returned.countDown()
        }
        assertFalse("the write finished although nothing reads it", returned.await(1, TimeUnit.SECONDS))

        session.close()

        assertTrue("the writer is still blocked 2 s after close", returned.await(2, TimeUnit.SECONDS))
        assertEquals(-1, result.get())
        assertNotNull("the child is still running 5 s after close", awaitExit(session, 5_000))
    }

    @Test
    fun readAfterCloseReturnsMinusOne() {
        val session = start("/system/bin/sh")
        session.close()
        val since = System.nanoTime()
        assertEquals(-1, session.read(ByteArray(16)))
        assertEquals(-1, session.read(ByteArray(16)))
        assertEquals(-1, session.write("echo hi\n".toByteArray()))
        assertEquals(-1, session.resize(30, 100))
        assertTrue((System.nanoTime() - since) / 1_000_000 < 500)
    }

    @Test
    fun closeWakesEveryReaderBlockedInRead() {
        val session = start("/system/bin/sh")
        val first = AtomicInteger(Int.MIN_VALUE)
        val second = AtomicInteger(Int.MIN_VALUE)
        val returned = CountDownLatch(2)
        drainUntilBlocked(session, first, returned)
        val parked = CountDownLatch(1)
        thread(isDaemon = true, name = "close-test-second-reader") {
            parked.countDown()
            second.set(session.read(ByteArray(16)))
            returned.countDown()
        }
        assertTrue(parked.await(2, TimeUnit.SECONDS))
        Thread.sleep(300)
        assertEquals("a reader returned before close", 2L, returned.count)

        session.close()

        assertTrue("a reader is still blocked 2 s after close", returned.await(2, TimeUnit.SECONDS))
        assertEquals(-1, first.get())
        assertEquals(-1, second.get())
        repeat(3) { assertEquals(-1, session.read(ByteArray(16))) }
    }

    @Test
    fun aWakeIsNeverUsedUp() {
        val (masterFd, pid) = PtyNative.forkPtyWithPid("/system/bin/sh", arrayOf("sh"), null, 24, 80)
        assertTrue("forkPty failed", masterFd >= 0 && pid > 0)
        started += ProotLauncher.Session(-1, pid)
        val wakeFd = PtyNative.wakeFd()
        try {
            assertTrue("eventfd failed", wakeFd >= 0)
            PtyNative.wake(wakeFd)
            val since = System.nanoTime()
            repeat(3) { assertEquals(-1, PtyNative.read(masterFd, wakeFd, ByteArray(16), 0, 16)) }
            assertEquals(-1, PtyNative.write(masterFd, wakeFd, "echo\n".toByteArray(), 0, 5))
            assertEquals(-1, PtyNative.read(masterFd, wakeFd, ByteArray(16), 0, 16))
            assertTrue((System.nanoTime() - since) / 1_000_000 < 500)
        } finally {
            if (wakeFd >= 0) PtyNative.close(wakeFd)
            PtyNative.close(masterFd)
        }
    }

    @Test
    fun closeTwiceIsSafe() {
        val session = start("/system/bin/sh")
        val result = AtomicInteger(Int.MIN_VALUE)
        val returned = CountDownLatch(1)
        drainUntilBlocked(session, result, returned)
        val closers = (1..4).map { thread { session.close() } }
        closers.forEach { it.join(2_000) }
        session.close()
        assertTrue(closers.none { it.isAlive })
        assertTrue(session.closed)
        assertTrue("the reader is still blocked 2 s after close", returned.await(2, TimeUnit.SECONDS))
        assertNotNull("the child is still running 5 s after close", awaitExit(session, 5_000))
    }
}
