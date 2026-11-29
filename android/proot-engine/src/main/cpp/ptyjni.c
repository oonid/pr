#include <jni.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <fcntl.h>
#include <termios.h>
#include <errno.h>
#include <signal.h>
#include <poll.h>
#include <sys/eventfd.h>
#include <sys/ioctl.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <sys/types.h>
#include <sys/stat.h>
#include <android/api-level.h>
#include <android/log.h>
#include <sys/resource.h>

#define UNUSED __attribute__((unused))
#define TAG "PTY"
#define STILL_RUNNING (-2)
#define WOKEN (-2)
#define IO_CHUNK 8192
#define LOGI(...) __android_log_print(ANDROID_LOG_INFO, TAG, __VA_ARGS__)
#define LOGE(...) __android_log_print(ANDROID_LOG_ERROR, TAG, __VA_ARGS__)

static int open_ptm(void) {
    int fd = open("/dev/ptmx", O_RDWR | O_NOCTTY | O_CLOEXEC | O_NONBLOCK);
    if (fd < 0) {
        LOGE("open /dev/ptmx: %s", strerror(errno));
        return -1;
    }
    return fd;
}

static int setup_slave(int ptm_fd) {
    if (grantpt(ptm_fd) < 0) {
        LOGE("grantpt: %s", strerror(errno));
        return -1;
    }
    if (unlockpt(ptm_fd) < 0) {
        LOGE("unlockpt: %s", strerror(errno));
        return -1;
    }
    struct termios tios;
    if (tcgetattr(ptm_fd, &tios) == 0) {
        tios.c_iflag |= IUTF8;
        if (tcsetattr(ptm_fd, TCSANOW, &tios) < 0) LOGE("tcsetattr: %s", strerror(errno));
    } else {
        LOGE("tcgetattr: %s", strerror(errno));
    }
    return 0;
}

static bool valid_size(jint rows, jint cols) {
    return rows > 0 && rows <= 0xffff && cols > 0 && cols <= 0xffff;
}

extern char **environ;

static void free_strings(char **strings) {
    if (!strings) return;
    for (char **p = strings; *p; p++) free(*p);
    free(strings);
}

static char *dup_jstring(JNIEnv *env, jstring js) {
    if (!js) return NULL;
    const char *utf = (*env)->GetStringUTFChars(env, js, NULL);
    if (!utf) return NULL;
    char *copy = strdup(utf);
    (*env)->ReleaseStringUTFChars(env, js, utf);
    return copy;
}

static char *dup_array_element(JNIEnv *env, jobjectArray array, jsize i) {
    jstring js = (jstring) (*env)->GetObjectArrayElement(env, array, i);
    char *copy = dup_jstring(env, js);
    (*env)->DeleteLocalRef(env, js);
    return copy;
}

static char **build_argv(JNIEnv *env, const char *cmd, jobjectArray jArgs) {
    jsize argc = jArgs ? (*env)->GetArrayLength(env, jArgs) : 0;
    char **argv = calloc((size_t) (argc > 0 ? argc : 1) + 1, sizeof(char *));
    if (!argv) return NULL;
    if (argc == 0) {
        argv[0] = strdup(cmd);
        if (!argv[0]) {
            free(argv);
            return NULL;
        }
        return argv;
    }
    for (jsize i = 0; i < argc; i++) {
        argv[i] = dup_array_element(env, jArgs, i);
        if (!argv[i]) {
            free_strings(argv);
            return NULL;
        }
    }
    return argv;
}

static size_t name_length(const char *entry) {
    const char *eq = strchr(entry, '=');
    return eq ? (size_t) (eq - entry) : strlen(entry);
}

static bool same_name(const char *a, const char *b) {
    size_t n = name_length(a);
    return n == name_length(b) && strncmp(a, b, n) == 0;
}

static bool overridden(char **overrides, size_t from, const char *entry) {
    for (size_t i = from; overrides[i]; i++)
        if (same_name(overrides[i], entry)) return true;
    return false;
}

static char **build_envp(JNIEnv *env, jobjectArray jEnvVars) {
    jsize pairs = jEnvVars ? (*env)->GetArrayLength(env, jEnvVars) / 2 : 0;
    char **overrides = calloc((size_t) pairs + 1, sizeof(char *));
    if (!overrides) return NULL;
    for (jsize i = 0; i < pairs; i++) {
        char *key = dup_array_element(env, jEnvVars, 2 * i);
        char *val = dup_array_element(env, jEnvVars, 2 * i + 1);
        if (!key || !val || asprintf(&overrides[i], "%s=%s", key, val) < 0) {
            overrides[i] = NULL;
            free(key);
            free(val);
            free_strings(overrides);
            return NULL;
        }
        free(key);
        free(val);
    }

    size_t inherited = 0;
    while (environ && environ[inherited]) inherited++;
    char **envp = calloc(inherited + (size_t) pairs + 1, sizeof(char *));
    if (!envp) {
        free_strings(overrides);
        return NULL;
    }
    size_t n = 0;
    for (size_t i = 0; i < inherited; i++) {
        if (overridden(overrides, 0, environ[i])) continue;
        envp[n] = strdup(environ[i]);
        if (!envp[n]) goto fail;
        n++;
    }
    for (jsize i = 0; i < pairs; i++) {
        if (overridden(overrides, (size_t) i + 1, overrides[i])) continue;
        envp[n] = strdup(overrides[i]);
        if (!envp[n]) goto fail;
        n++;
    }
    free_strings(overrides);
    return envp;

fail:
    free_strings(overrides);
    free_strings(envp);
    return NULL;
}

static void write_str(const char *s) {
    (void) write(STDERR_FILENO, s, strlen(s));
}

static void reset_signals(void) {
    sigset_t none;
    sigemptyset(&none);
    sigprocmask(SIG_SETMASK, &none, NULL);
    for (int sig = 1; sig < NSIG; sig++)
        if (sig != SIGKILL && sig != SIGSTOP) signal(sig, SIG_DFL);
}

static int descriptor_limit(void) {
    struct rlimit rl;
    if (getrlimit(RLIMIT_NOFILE, &rl) != 0 || rl.rlim_cur == RLIM_INFINITY) return 65536;
    if (rl.rlim_cur < 1024) return 1024;
    if (rl.rlim_cur > 65536) return 65536;
    return (int) rl.rlim_cur;
}

static void close_inherited_fds(bool use_close_range, int fd_limit) {
    if (use_close_range && syscall(SYS_close_range, 3, ~0U, 0) == 0) return;
    for (int fd = 3; fd < fd_limit; fd++) close(fd);
}

static void exec_child(const char *pts_name, const char *cmd, char **argv, char **envp,
                       bool use_close_range, int fd_limit) {
    reset_signals();
    setsid();
    int pts_fd = open(pts_name, O_RDWR);
    if (pts_fd < 0) _exit(127);
    dup2(pts_fd, STDIN_FILENO);
    dup2(pts_fd, STDOUT_FILENO);
    dup2(pts_fd, STDERR_FILENO);
    close_inherited_fds(use_close_range, fd_limit);

    execve(cmd, argv, envp);

    int err = errno;
    char digits[12];
    int i = sizeof(digits);
    digits[--i] = '\0';
    do {
        digits[--i] = (char) ('0' + err % 10);
        err /= 10;
    } while (err > 0 && i > 0);
    write_str("execve failed for '");
    write_str(cmd);
    write_str("' (errno ");
    write_str(&digits[i]);
    write_str(")\n");
    _exit(127);
}

JNIEXPORT jint JNICALL
Java_id_or_oo_pr_engine_PtyNative_nativeForkPty(
    JNIEnv *env, jclass cls UNUSED, jstring jCmd, jobjectArray jArgs, jobjectArray jEnvVars,
    jint rows, jint cols, jintArray jPidOut) {

    char *cmd = dup_jstring(env, jCmd);
    char **argv = cmd ? build_argv(env, cmd, jArgs) : NULL;
    char **envp = argv ? build_envp(env, jEnvVars) : NULL;
    if (!envp) {
        LOGE("forkPty: could not copy the command, arguments or environment");
        goto fail;
    }

    int ptm_fd = open_ptm();
    if (ptm_fd < 0) goto fail;

    if (setup_slave(ptm_fd) < 0) {
        close(ptm_fd);
        goto fail;
    }

    if (valid_size(rows, cols)) {
        struct winsize ws;
        memset(&ws, 0, sizeof(ws));
        ws.ws_row = (unsigned short) rows;
        ws.ws_col = (unsigned short) cols;
        ioctl(ptm_fd, TIOCSWINSZ, &ws);
    }

    char pts_name[64];
    int err = ptsname_r(ptm_fd, pts_name, sizeof(pts_name));
    if (err != 0) {
        LOGE("ptsname_r: %s", strerror(err));
        close(ptm_fd);
        goto fail;
    }

    bool use_close_range = android_get_device_api_level() >= 33;
    int fd_limit = descriptor_limit();

    pid_t pid = fork();
    if (pid < 0) {
        LOGE("fork: %s", strerror(errno));
        close(ptm_fd);
        goto fail;
    }

    if (pid == 0) {
        close(ptm_fd);
        exec_child(pts_name, cmd, argv, envp, use_close_range, fd_limit);
    }

    free(cmd);
    free_strings(argv);
    free_strings(envp);
    if (jPidOut && (*env)->GetArrayLength(env, jPidOut) > 0) {
        jint child = (jint) pid;
        (*env)->SetIntArrayRegion(env, jPidOut, 0, 1, &child);
    }
    return ptm_fd;

fail:
    free(cmd);
    free_strings(argv);
    free_strings(envp);
    return -1;
}

static bool slice_in_bounds(JNIEnv *env, jbyteArray jBuf, jint offset, jint length) {
    jsize size = (*env)->GetArrayLength(env, jBuf);
    if (offset < 0 || length < 0 || offset > size - length) {
        jclass cls = (*env)->FindClass(env, "java/lang/ArrayIndexOutOfBoundsException");
        if (cls) (*env)->ThrowNew(env, cls, "offset/length outside the array");
        return false;
    }
    return true;
}

static int await_fd(int fd, short events, int wake_fd) {
    if (fd < 0) return -1;
    struct pollfd fds[2] = {
        {.fd = fd, .events = events},
        {.fd = wake_fd, .events = POLLIN},
    };
    if (poll(fds, 2, -1) < 0) return errno == EINTR ? 0 : -1;
    if (fds[1].revents) return WOKEN;
    return 1;
}

JNIEXPORT jint JNICALL
Java_id_or_oo_pr_engine_PtyNative_nativeRead(
    JNIEnv *env, jclass cls UNUSED, jint fd, jint wakeFd, jbyteArray jBuf, jint offset, jint length) {

    if (!slice_in_bounds(env, jBuf, offset, length)) return -1;
    int ready = await_fd(fd, POLLIN, wakeFd);
    if (ready == WOKEN || ready < 0) return -1;
    if (ready == 0) return 0;
    jbyte chunk[IO_CHUNK];
    ssize_t n = read(fd, chunk, (size_t) (length < IO_CHUNK ? length : IO_CHUNK));
    if (n > 0) (*env)->SetByteArrayRegion(env, jBuf, offset, (jsize) n, chunk);

    if (n < 0) {
        if (errno == EAGAIN || errno == EINTR) return 0;
        return -1;
    }
    return (jint) n;
}

JNIEXPORT jint JNICALL
Java_id_or_oo_pr_engine_PtyNative_nativeWrite(
    JNIEnv *env, jclass cls UNUSED, jint fd, jint wakeFd, jbyteArray jBuf, jint offset, jint length) {

    if (!slice_in_bounds(env, jBuf, offset, length)) return -1;
    jbyte chunk[IO_CHUNK];
    jint done = 0;
    while (done < length) {
        jint count = length - done < IO_CHUNK ? length - done : IO_CHUNK;
        (*env)->GetByteArrayRegion(env, jBuf, offset + done, count, chunk);
        jint sent = 0;
        while (sent < count) {
            int ready = await_fd(fd, POLLOUT, wakeFd);
            if (ready == WOKEN) return -1;
            if (ready < 0) return done + sent > 0 ? done + sent : -1;
            if (ready == 0) continue;
            ssize_t n = write(fd, chunk + sent, (size_t) (count - sent));
            if (n < 0 && (errno == EINTR || errno == EAGAIN)) continue;
            if (n < 0) return done + sent > 0 ? done + sent : -1;
            sent += (jint) n;
        }
        done += count;
    }
    return done;
}

JNIEXPORT jint JNICALL
Java_id_or_oo_pr_engine_PtyNative_nativeResize(
    JNIEnv *env UNUSED, jclass cls UNUSED, jint fd, jint rows, jint cols) {

    if (!valid_size(rows, cols)) return -1;
    struct winsize ws;
    memset(&ws, 0, sizeof(ws));
    ws.ws_row = (unsigned short) rows;
    ws.ws_col = (unsigned short) cols;
    return ioctl(fd, TIOCSWINSZ, &ws);
}

JNIEXPORT jint JNICALL
Java_id_or_oo_pr_engine_PtyNative_nativeWaitPid(JNIEnv *env UNUSED, jclass cls UNUSED, jint pid) {
    int status;
    pid_t result = waitpid(pid, &status, WNOHANG);
    if (result < 0) return -1;
    if (result == 0) return STILL_RUNNING;
    if (WIFEXITED(status)) return WEXITSTATUS(status);
    if (WIFSIGNALED(status)) return 128 + WTERMSIG(status);
    return -1;
}

/* Block until @pid exits and reap it: exit code, or 128 + signal; -1 on error. */
JNIEXPORT jint JNICALL
Java_id_or_oo_pr_engine_PtyNative_nativeWaitPidBlocking(JNIEnv *env UNUSED, jclass cls UNUSED, jint pid) {
    int status;
    pid_t result;
    do {
        result = waitpid(pid, &status, 0);
    } while (result < 0 && errno == EINTR);
    if (result < 0) return -1;
    if (WIFEXITED(status)) return WEXITSTATUS(status);
    if (WIFSIGNALED(status)) return 128 + WTERMSIG(status);
    return -1;
}

JNIEXPORT jint JNICALL
Java_id_or_oo_pr_engine_PtyNative_nativeWakeFd(JNIEnv *env UNUSED, jclass cls UNUSED) {
    return eventfd(0, EFD_CLOEXEC | EFD_NONBLOCK);
}

JNIEXPORT void JNICALL
Java_id_or_oo_pr_engine_PtyNative_nativeWake(JNIEnv *env UNUSED, jclass cls UNUSED, jint fd) {
    eventfd_write(fd, 1);
}

JNIEXPORT void JNICALL
Java_id_or_oo_pr_engine_PtyNative_nativeClose(JNIEnv *env UNUSED, jclass cls UNUSED, jint fd) {
    close(fd);
}
