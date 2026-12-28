/* Minimal FFI wrapper for libc functions whose names or types conflict with
 * Loi keywords or C prelude headers. Both backends link directly against
 * libc; this file is only needed where C names/types cannot be expressed
 * exactly in Loi.
 *
 * TODO(ffi): replace the remaining manual wrappers with direct `extern flow`
 * declarations where C names/types allow, then retire this file. */
#include <stdlib.h>
#include <stdint.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <io.h>
#include <errno.h>
#include <stdio.h>

char *loi_ffi_getenv(const char *name) {
    return getenv(name);
}

int32_t loi_ffi_open(const char *path, int32_t flags, int32_t mode) {
    int f = (int)flags;
#ifdef _WIN32
    /* Loi callers pass POSIX-like flags (0=read, 1=write-truncate-create).
       Translate to Windows CRT flags and force binary mode so byte counts
       match the C11 backend / POSIX behavior. */
    if (f == 0) {
        f = _O_RDONLY | _O_BINARY;
    } else if (f == 1) {
        f = _O_WRONLY | _O_CREAT | _O_TRUNC | _O_BINARY;
        if (mode == 0) mode = 0644;
    } else {
#ifdef _O_BINARY
        f |= _O_BINARY;
#endif
    }
    return (int32_t)_open(path, f, (int)mode);
#else
    (void)mode;
    return (int32_t)open(path, f, (mode_t)mode);
#endif
}

int64_t loi_ffi_read(int32_t fd, int8_t *data, uint64_t n) {
    return (int64_t)read(fd, data, (unsigned int)n);
}

int64_t loi_ffi_write(int32_t fd, const int8_t *data, uint64_t n) {
    return (int64_t)write(fd, data, (unsigned int)n);
}

int32_t loi_ffi_stat(const char *path, int8_t *info) {
    return (int32_t)stat(path, (struct stat *)info);
}

int32_t *loi_ffi_errno_location(void) {
    return _errno();
}

int8_t *loi_ffi_stdin(void) {
    return (int8_t *)stdin;
}

int8_t *loi_ffi_stdout(void) {
    return (int8_t *)stdout;
}

int8_t *loi_ffi_fopen(const char *path, const char *mode) {
    return (int8_t *)fopen(path, mode);
}

int32_t loi_ffi_fclose(int8_t *stream) {
    return fclose((FILE *)stream);
}

uint64_t loi_ffi_fread(int8_t *data, uint64_t size, uint64_t count, int8_t *stream) {
    return (uint64_t)fread(data, (size_t)size, (size_t)count, (FILE *)stream);
}

uint64_t loi_ffi_fwrite(const int8_t *data, uint64_t size, uint64_t count, int8_t *stream) {
    return (uint64_t)fwrite(data, (size_t)size, (size_t)count, (FILE *)stream);
}

int32_t loi_ffi_fflush(int8_t *stream) {
    return fflush((FILE *)stream);
}

int32_t loi_ffi_fseek(int8_t *stream, int64_t offset, int32_t whence) {
    return fseek((FILE *)stream, (long)offset, whence);
}

int64_t loi_ffi_ftell(int8_t *stream) {
    return (int64_t)ftell((FILE *)stream);
}

int32_t loi_ffi_remove(const char *path) {
    return remove(path);
}

/* ---- Socket wrappers ----------------------------------------------------- */
/* Thin wrappers around socket(2)/connect/send/recv so Loi can do TCP without
 * a C shim. On Windows these use Winsock; on POSIX they use the BSD socket
 * API directly. */

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <winsock2.h>
#include <ws2tcpip.h>

typedef int (WSAAPI *wsa_startup_t)(WORD, LPWSADATA);
typedef SOCKET (WSAAPI *socket_t)(int, int, int);
typedef int (WSAAPI *connect_t)(SOCKET, const struct sockaddr *, int);
typedef int (WSAAPI *closesocket_t)(SOCKET);
typedef int (WSAAPI *send_t)(SOCKET, const char *, int, int);
typedef int (WSAAPI *recv_t)(SOCKET, char *, int, int);
typedef int (WSAAPI *inet_pton_t)(int, const char *, void *);
typedef unsigned short (WSAAPI *htons_t)(unsigned short);

static HMODULE loi_ffi_ws2_module = NULL;
static wsa_startup_t p_WSAStartup = NULL;
static socket_t p_socket = NULL;
static connect_t p_connect = NULL;
static closesocket_t p_closesocket = NULL;
static send_t p_send = NULL;
static recv_t p_recv = NULL;
static inet_pton_t p_inet_pton = NULL;
static htons_t p_htons = NULL;

static int loi_ffi_socket_winsock_init(void) {
    if (loi_ffi_ws2_module == NULL) {
        loi_ffi_ws2_module = LoadLibraryA("ws2_32.dll");
        if (loi_ffi_ws2_module == NULL) {
            return -1;
        }
        p_WSAStartup = (wsa_startup_t)GetProcAddress(loi_ffi_ws2_module, "WSAStartup");
        p_socket = (socket_t)GetProcAddress(loi_ffi_ws2_module, "socket");
        p_connect = (connect_t)GetProcAddress(loi_ffi_ws2_module, "connect");
        p_closesocket = (closesocket_t)GetProcAddress(loi_ffi_ws2_module, "closesocket");
        p_send = (send_t)GetProcAddress(loi_ffi_ws2_module, "send");
        p_recv = (recv_t)GetProcAddress(loi_ffi_ws2_module, "recv");
        p_inet_pton = (inet_pton_t)GetProcAddress(loi_ffi_ws2_module, "InetPtonA");
        p_htons = (htons_t)GetProcAddress(loi_ffi_ws2_module, "htons");
        if (p_WSAStartup == NULL || p_socket == NULL || p_connect == NULL ||
            p_closesocket == NULL || p_send == NULL || p_recv == NULL ||
            p_inet_pton == NULL || p_htons == NULL) {
            return -1;
        }
        WSADATA wsa;
        if (p_WSAStartup(MAKEWORD(2, 2), &wsa) != 0) {
            return -1;
        }
    }
    return 0;
}

int32_t loi_ffi_socket_connect(const int8_t *host, uint32_t port) {
    if (loi_ffi_socket_winsock_init() != 0) {
        return -1;
    }
    if (host == NULL || port == 0 || port > 65535) {
        return -1;
    }
    SOCKET fd = p_socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (fd == INVALID_SOCKET) {
        return -1;
    }
    struct sockaddr_in address;
    memset(&address, 0, sizeof(address));
    address.sin_family = AF_INET;
    address.sin_port = p_htons((u_short)port);
    if (p_inet_pton(AF_INET, (const char *)host, &address.sin_addr) != 1) {
        p_closesocket(fd);
        return -1;
    }
    if (p_connect(fd, (struct sockaddr *)&address, sizeof(address)) != 0) {
        p_closesocket(fd);
        return -1;
    }
    return (int32_t)fd;
}

int64_t loi_ffi_socket_send(int32_t fd, const int8_t *data, uint64_t n) {
    if (fd < 0 || data == NULL) {
        return -1;
    }
    int sent = p_send((SOCKET)fd, data, (int)n, 0);
    return sent < 0 ? -1 : (int64_t)sent;
}

int64_t loi_ffi_socket_recv(int32_t fd, int8_t *data, uint64_t n) {
    if (fd < 0 || data == NULL) {
        return -1;
    }
    int received = p_recv((SOCKET)fd, data, (int)n, 0);
    return received < 0 ? -1 : (int64_t)received;
}

int32_t loi_ffi_socket_close(int32_t fd) {
    if (fd < 0) {
        return -1;
    }
    return p_closesocket((SOCKET)fd) == 0 ? 0 : -1;
}
#else
#include <arpa/inet.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include <unistd.h>

int32_t loi_ffi_socket_connect(const int8_t *host, uint32_t port) {
    if (host == NULL || port == 0 || port > 65535) {
        return -1;
    }
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) {
        return -1;
    }
    struct sockaddr_in address;
    memset(&address, 0, sizeof(address));
    address.sin_family = AF_INET;
    address.sin_port = htons((uint16_t)port);
    if (inet_pton(AF_INET, (const char *)host, &address.sin_addr) != 1) {
        close(fd);
        return -1;
    }
    if (connect(fd, (struct sockaddr *)&address, sizeof(address)) != 0) {
        close(fd);
        return -1;
    }
    return fd;
}

int64_t loi_ffi_socket_send(int32_t fd, const int8_t *data, uint64_t n) {
    if (fd < 0 || data == NULL) {
        return -1;
    }
    ssize_t sent = send(fd, data, (size_t)n, 0);
    return sent < 0 ? -1 : (int64_t)sent;
}

int64_t loi_ffi_socket_recv(int32_t fd, int8_t *data, uint64_t n) {
    if (fd < 0 || data == NULL) {
        return -1;
    }
    ssize_t received = recv(fd, data, (size_t)n, 0);
    return received < 0 ? -1 : (int64_t)received;
}

int32_t loi_ffi_socket_close(int32_t fd) {
    if (fd < 0) {
        return -1;
    }
    return close(fd) == 0 ? 0 : -1;
}
#endif

/* ---- Process spawning wrappers ------------------------------------------ */
/* A small slot table keeps per-process captured output (stdout/stderr) and
 * exit code so Loi can read it back through plain integer handles. */

#define LOI_PROCESS_SLOTS 64

typedef struct {
    int used;
    char *out;
    size_t out_len;
    char *err;
    size_t err_len;
    int32_t status;
} LoiProcess;

static LoiProcess loi_process_table[LOI_PROCESS_SLOTS];

static char *loi_ffi_process_temp_cstr(const int8_t *slice, uint64_t len) {
    if (len > 0 && slice == NULL) {
        return NULL;
    }
    char *text = (char *)malloc((size_t)len + 1);
    if (text == NULL) {
        return NULL;
    }
    if (len > 0) {
        memcpy(text, slice, (size_t)len);
    }
    text[len] = '\0';
    return text;
}

static int loi_ffi_process_slurp(FILE *file, char **out, size_t *out_len) {
    *out = NULL;
    *out_len = 0;
    if (fseek(file, 0, SEEK_END) != 0) {
        return -1;
    }
    long end = ftell(file);
    if (end < 0) {
        return -1;
    }
    rewind(file);
    size_t len = (size_t)end;
    if (len == 0) {
        return 0;
    }
    char *buffer = (char *)malloc(len);
    if (buffer == NULL) {
        return -1;
    }
    if (fread(buffer, 1, len, file) != len) {
        free(buffer);
        return -1;
    }
    *out = buffer;
    *out_len = len;
    return 0;
}

static LoiProcess *loi_ffi_process_slot(int32_t handle) {
    if (handle <= 0 || (size_t)handle > LOI_PROCESS_SLOTS) {
        return NULL;
    }
    LoiProcess *slot = &loi_process_table[handle - 1];
    return slot->used ? slot : NULL;
}

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <io.h>

static void loi_ffi_process_append_win_arg(char **buffer, size_t *length,
                                           size_t *capacity, const char *arg) {
    size_t arg_len = strlen(arg);
    size_t needed = *length + arg_len * 2 + 8;
    if (needed > *capacity) {
        size_t next = needed < 64 ? 64 : needed * 2;
        char *grown = (char *)realloc(*buffer, next);
        if (grown == NULL) {
            return;
        }
        *buffer = grown;
        *capacity = next;
    }
    if (*length > 0) {
        (*buffer)[(*length)++] = ' ';
    }
    (*buffer)[(*length)++] = '"';
    size_t backslashes = 0;
    for (size_t i = 0; i < arg_len; ++i) {
        char c = arg[i];
        if (c == '\\') {
            backslashes++;
        } else if (c == '"') {
            for (size_t j = 0; j < backslashes * 2 + 1; ++j) {
                (*buffer)[(*length)++] = '\\';
            }
            (*buffer)[(*length)++] = '"';
            backslashes = 0;
        } else {
            for (size_t j = 0; j < backslashes; ++j) {
                (*buffer)[(*length)++] = '\\';
            }
            (*buffer)[(*length)++] = c;
            backslashes = 0;
        }
    }
    for (size_t j = 0; j < backslashes * 2; ++j) {
        (*buffer)[(*length)++] = '\\';
    }
    (*buffer)[(*length)++] = '"';
    (*buffer)[*length] = '\0';
}

static int loi_ffi_process_parse_command(const char *command,
                                         char ***argv_out, size_t *argc_out) {
    char **argv = NULL;
    size_t argc = 0;
    size_t capacity = 0;
    const char *p = command;
    while (*p != '\0') {
        while (*p == ' ' || *p == '\t') {
            p++;
        }
        if (*p == '\0') {
            break;
        }
        size_t length = 0;
        size_t cap = 32;
        char *token = (char *)malloc(cap);
        if (token == NULL) {
            for (size_t i = 0; i < argc; ++i) free(argv[i]);
            free(argv);
            return -1;
        }
        int quoted = 0;
        while (*p != '\0') {
            char c = *p++;
            if (c == '\'') {
                quoted = !quoted;
                continue;
            }
            if (!quoted && (c == ' ' || c == '\t')) {
                break;
            }
            if (!quoted && c == '\\' && *p != '\0') {
                c = *p++;
            }
            if (length + 2 > cap) {
                cap *= 2;
                char *grown = (char *)realloc(token, cap);
                if (grown == NULL) {
                    free(token);
                    for (size_t i = 0; i < argc; ++i) free(argv[i]);
                    free(argv);
                    return -1;
                }
                token = grown;
            }
            token[length++] = c;
        }
        token[length] = '\0';
        if (argc == capacity) {
            size_t next = capacity == 0 ? 8 : capacity * 2;
            char **grown = (char **)realloc(argv, next * sizeof(char *));
            if (grown == NULL) {
                free(token);
                for (size_t i = 0; i < argc; ++i) free(argv[i]);
                free(argv);
                return -1;
            }
            argv = grown;
            capacity = next;
        }
        argv[argc++] = token;
    }
    *argv_out = argv;
    *argc_out = argc;
    return argc > 0 ? 0 : -1;
}

static char *loi_ffi_process_read_handle(HANDLE handle, size_t *out_len) {
    LARGE_INTEGER size;
    if (!GetFileSizeEx(handle, &size) || size.QuadPart < 0) {
        return NULL;
    }
    *out_len = (size_t)size.QuadPart;
    if (*out_len == 0) {
        return NULL;
    }
    char *data = (char *)malloc(*out_len);
    if (data == NULL) {
        return NULL;
    }
    LARGE_INTEGER zero;
    zero.QuadPart = 0;
    SetFilePointerEx(handle, zero, NULL, FILE_BEGIN);
    DWORD total = 0;
    while (total < (DWORD)*out_len) {
        DWORD got = 0;
        if (!ReadFile(handle, data + total, (DWORD)*out_len - total, &got,
                      NULL) || got == 0) {
            break;
        }
        total += got;
    }
    *out_len = total;
    return data;
}

static FILE *loi_ffi_process_temp_file(char *path, DWORD path_len) {
    if (GetTempPathA(path_len, path) == 0) {
        return NULL;
    }
    if (GetTempFileNameA(path, "loi", 0, path) == 0) {
        return NULL;
    }
    return fopen(path, "w+b");
}

int32_t loi_ffi_process_spawn(const int8_t *command, uint64_t len) {
    char *text = loi_ffi_process_temp_cstr(command, len);
    if (text == NULL) {
        return -1;
    }

    /* Wrap the command in cmd.exe /c "..." so shell builtins (echo, dir, Ã¢â‚¬Â¦)
     * work on Windows just like /bin/sh -c on POSIX. */
    size_t wrapped_len = strlen(text) + 16;
    char *wrapped = (char *)malloc(wrapped_len);
    if (wrapped == NULL) {
        free(text);
        return -1;
    }
    /* Pass through to cmd /c. Don't add extra outer quotes: cmd /c has
       quirky quote-stripping when the whole argument is quoted. */
    sprintf(wrapped, "cmd /c %s", text);

    char **argv = NULL;
    size_t argc = 0;
    if (loi_ffi_process_parse_command(wrapped, &argv, &argc) != 0) {
        free(text);
        free(wrapped);
        return -1;
    }
    free(text);

    char *cmdline = NULL;
    size_t cmd_len = 0;
    size_t cmd_cap = 0;
    for (size_t i = 0; i < argc; ++i) {
        loi_ffi_process_append_win_arg(&cmdline, &cmd_len, &cmd_cap, argv[i]);
    }
    free(wrapped);
    for (size_t i = 0; i < argc; ++i) free(argv[i]);
    free(argv);
    if (cmdline == NULL) {
        return -1;
    }

    char out_path[MAX_PATH];
    char err_path[MAX_PATH];
    FILE *out_file = loi_ffi_process_temp_file(out_path, MAX_PATH);
    FILE *err_file = loi_ffi_process_temp_file(err_path, MAX_PATH);
    if (out_file == NULL || err_file == NULL) {
        if (out_file) fclose(out_file);
        if (err_file) fclose(err_file);
        free(cmdline);
        return -1;
    }
    fflush(out_file);
    fflush(err_file);

    SECURITY_ATTRIBUTES sa;
    sa.nLength = sizeof(sa);
    sa.lpSecurityDescriptor = NULL;
    sa.bInheritHandle = TRUE;
    HANDLE out_handle = CreateFileA(out_path, GENERIC_READ | GENERIC_WRITE,
                                    FILE_SHARE_READ | FILE_SHARE_WRITE, &sa,
                                    OPEN_EXISTING, FILE_ATTRIBUTE_TEMPORARY,
                                    NULL);
    HANDLE err_handle = CreateFileA(err_path, GENERIC_READ | GENERIC_WRITE,
                                    FILE_SHARE_READ | FILE_SHARE_WRITE, &sa,
                                    OPEN_EXISTING, FILE_ATTRIBUTE_TEMPORARY,
                                    NULL);
    HANDLE nul_handle = CreateFileA("NUL", GENERIC_READ,
                                    FILE_SHARE_READ | FILE_SHARE_WRITE, &sa,
                                    OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL,
                                    NULL);
    if (out_handle == INVALID_HANDLE_VALUE ||
        err_handle == INVALID_HANDLE_VALUE ||
        nul_handle == INVALID_HANDLE_VALUE) {
        if (out_handle != INVALID_HANDLE_VALUE) CloseHandle(out_handle);
        if (err_handle != INVALID_HANDLE_VALUE) CloseHandle(err_handle);
        if (nul_handle != INVALID_HANDLE_VALUE) CloseHandle(nul_handle);
        fclose(out_file);
        fclose(err_file);
        _unlink(out_path);
        _unlink(err_path);
        free(cmdline);
        return -1;
    }

    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    memset(&si, 0, sizeof(si));
    memset(&pi, 0, sizeof(pi));
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdInput = nul_handle;
    si.hStdOutput = out_handle;
    si.hStdError = err_handle;
    /* lpApplicationName is NULL so lpCommandLine carries the full command. */
    BOOL started = CreateProcessA(NULL, cmdline, NULL, NULL, TRUE,
                                  CREATE_NO_WINDOW, NULL, NULL, &si, &pi);
    DWORD exit_code = (DWORD)-1;
    if (started) {
        WaitForSingleObject(pi.hProcess, INFINITE);
        GetExitCodeProcess(pi.hProcess, &exit_code);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    }
    CloseHandle(nul_handle);
    fclose(out_file);
    fclose(err_file);
    free(cmdline);
    if (!started) {
        CloseHandle(out_handle);
        CloseHandle(err_handle);
        _unlink(out_path);
        _unlink(err_path);
        return -1;
    }
    size_t out_len = 0;
    size_t err_len = 0;
    char *out = loi_ffi_process_read_handle(out_handle, &out_len);
    char *err = loi_ffi_process_read_handle(err_handle, &err_len);
    CloseHandle(out_handle);
    CloseHandle(err_handle);
    _unlink(out_path);
    _unlink(err_path);

    int32_t handle = -1;
    for (size_t i = 0; i < LOI_PROCESS_SLOTS; i++) {
        if (!loi_process_table[i].used) {
            handle = (int32_t)i + 1;
            break;
        }
    }
    if (handle < 0) {
        free(out);
        free(err);
        return -1;
    }
    LoiProcess *slot = &loi_process_table[handle - 1];
    slot->used = 1;
    slot->out = out;
    slot->out_len = out_len;
    slot->err = err;
    slot->err_len = err_len;
    slot->status = (int32_t)exit_code;
    return handle;
}
#else
#include <sys/types.h>
#include <sys/wait.h>
#include <unistd.h>

int32_t loi_ffi_process_spawn(const int8_t *command, uint64_t len) {
    char *text = loi_ffi_process_temp_cstr(command, len);
    if (text == NULL) {
        return -1;
    }
    FILE *out_file = tmpfile();
    FILE *err_file = tmpfile();
    if (out_file == NULL || err_file == NULL) {
        free(text);
        if (out_file != NULL) {
            fclose(out_file);
        }
        if (err_file != NULL) {
            fclose(err_file);
        }
        return -1;
    }

    pid_t pid = fork();
    if (pid < 0) {
        free(text);
        fclose(out_file);
        fclose(err_file);
        return -1;
    }
    if (pid == 0) {
        if (dup2(fileno(out_file), STDOUT_FILENO) < 0 ||
            dup2(fileno(err_file), STDERR_FILENO) < 0) {
            _exit(126);
        }
        execl("/bin/sh", "sh", "-c", text, (char *)NULL);
        _exit(127);
    }
    free(text);

    int wait_status = 0;
    while (waitpid(pid, &wait_status, 0) < 0) {
        if (errno != EINTR) {
            fclose(out_file);
            fclose(err_file);
            return -1;
        }
    }

    char *out = NULL;
    char *err = NULL;
    size_t out_len = 0;
    size_t err_len = 0;
    int ok = loi_ffi_process_slurp(out_file, &out, &out_len) == 0 &&
             loi_ffi_process_slurp(err_file, &err, &err_len) == 0;
    fclose(out_file);
    fclose(err_file);
    if (!ok) {
        free(out);
        free(err);
        return -1;
    }

    int32_t handle = -1;
    for (size_t i = 0; i < LOI_PROCESS_SLOTS; i++) {
        if (!loi_process_table[i].used) {
            handle = (int32_t)i + 1;
            break;
        }
    }
    if (handle < 0) {
        free(out);
        free(err);
        return -1;
    }

    LoiProcess *slot = &loi_process_table[handle - 1];
    slot->used = 1;
    slot->out = out;
    slot->out_len = out_len;
    slot->err = err;
    slot->err_len = err_len;
    if (WIFEXITED(wait_status)) {
        slot->status = (int32_t)WEXITSTATUS(wait_status);
    } else if (WIFSIGNALED(wait_status)) {
        slot->status = 128 + (int32_t)WTERMSIG(wait_status);
    } else {
        slot->status = -1;
    }
    return handle;
}
#endif

int64_t loi_ffi_process_output_len(int32_t handle, int32_t which) {
    LoiProcess *slot = loi_ffi_process_slot(handle);
    if (slot == NULL) {
        return -1;
    }
    if (which == 0) {
        return (int64_t)slot->out_len;
    }
    if (which == 1) {
        return (int64_t)slot->err_len;
    }
    return -1;
}

int64_t loi_ffi_process_read_output(int32_t handle, int32_t which,
                                    int8_t *data, uint64_t data_len) {
    LoiProcess *slot = loi_ffi_process_slot(handle);
    if (slot == NULL || data == NULL) {
        return -1;
    }
    const char *source = NULL;
    size_t source_len = 0;
    if (which == 0) {
        source = slot->out;
        source_len = slot->out_len;
    } else if (which == 1) {
        source = slot->err;
        source_len = slot->err_len;
    } else {
        return -1;
    }
    size_t count = source_len < data_len ? source_len : data_len;
    if (count > 0) {
        memcpy(data, source, count);
    }
    return (int64_t)source_len;
}

int32_t loi_ffi_process_exit_code(int32_t handle) {
    LoiProcess *slot = loi_ffi_process_slot(handle);
    return slot == NULL ? -1 : slot->status;
}

void loi_ffi_process_release(int32_t handle) {
    LoiProcess *slot = loi_ffi_process_slot(handle);
    if (slot == NULL) {
        return;
    }
    free(slot->out);
    free(slot->err);
    slot->out = NULL;
    slot->err = NULL;
    slot->out_len = 0;
    slot->err_len = 0;
    slot->status = -1;
    slot->used = 0;
}

/* ---- Thread and mutex wrappers ------------------------------------------ */
/* Thin wrappers around POSIX pthreads and Win32 threads so Loi can spawn
 * threads and synchronize with mutexes. Each thread runs a Loi flow whose
 * entry point is a function pointer of type `int32_t (*)(int32_t)`, taking
 * an integer argument and returning an integer result. */

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

/* Windows thread handle table for joining. */
#define LOI_THREAD_SLOTS 64

typedef struct {
    int used;
    HANDLE handle;
    int32_t result;
} LoiThread;

static LoiThread loi_thread_table[LOI_THREAD_SLOTS];

struct thread_arg {
    int32_t (*fn)(int32_t);
    int32_t arg;
};

static DWORD WINAPI loi_ffi_thread_proc(LPVOID arg) {
    typedef int32_t (*thread_fn_t)(int32_t);
    struct thread_arg *ta = (struct thread_arg *)arg;
    int32_t result = ta->fn(ta->arg);
    free(ta);
    return (DWORD)result;
}

int32_t loi_ffi_thread_create(int32_t (*fn)(int32_t), int32_t arg) {
    for (int i = 0; i < LOI_THREAD_SLOTS; i++) {
        if (!loi_thread_table[i].used) {
            struct thread_arg *ta = malloc(sizeof(struct thread_arg));
            if (ta == NULL) return -1;
            ta->fn = fn;
            ta->arg = arg;
            HANDLE h = CreateThread(NULL, 0, loi_ffi_thread_proc, ta, 0, NULL);
            if (h == NULL) {
                free(ta);
                return -1;
            }
            loi_thread_table[i].used = 1;
            loi_thread_table[i].handle = h;
            return i;
        }
    }
    return -1;
}

int32_t loi_ffi_thread_join(int32_t handle, int32_t *result_out) {
    if (handle < 0 || handle >= LOI_THREAD_SLOTS || !loi_thread_table[handle].used) {
        return -1;
    }
    HANDLE h = loi_thread_table[handle].handle;
    if (WaitForSingleObject(h, INFINITE) != WAIT_OBJECT_0) {
        return -1;
    }
    DWORD dw;
    if (!GetExitCodeThread(h, &dw)) {
        CloseHandle(h);
        loi_thread_table[handle].used = 0;
        return -1;
    }
    CloseHandle(h);
    loi_thread_table[handle].used = 0;
    if (result_out != NULL) *result_out = (int32_t)dw;
    return 0;
}

int32_t loi_ffi_mutex_create(void) {
    /* On Windows, CRITICAL_SECTION is a struct, not a handle. Allocate one. */
    CRITICAL_SECTION *cs = malloc(sizeof(CRITICAL_SECTION));
    if (cs == NULL) return -1;
    InitializeCriticalSection(cs);
    /* Store the pointer in a handle table. For simplicity, store it as an int. */
    /* We reuse the thread table slots but store the pointer in handle field. */
    for (int i = 0; i < LOI_THREAD_SLOTS; i++) {
        if (!loi_thread_table[i].used) {
            loi_thread_table[i].used = 1;
            loi_thread_table[i].handle = (HANDLE)cs;
            return i;
        }
    }
    free(cs);
    return -1;
}

void loi_ffi_mutex_lock(int32_t handle) {
    if (handle < 0 || handle >= LOI_THREAD_SLOTS || !loi_thread_table[handle].used) return;
    EnterCriticalSection((CRITICAL_SECTION *)loi_thread_table[handle].handle);
}

void loi_ffi_mutex_unlock(int32_t handle) {
    if (handle < 0 || handle >= LOI_THREAD_SLOTS || !loi_thread_table[handle].used) return;
    LeaveCriticalSection((CRITICAL_SECTION *)loi_thread_table[handle].handle);
}

void loi_ffi_mutex_destroy(int32_t handle) {
    if (handle < 0 || handle >= LOI_THREAD_SLOTS || !loi_thread_table[handle].used) return;
    CRITICAL_SECTION *cs = (CRITICAL_SECTION *)loi_thread_table[handle].handle;
    DeleteCriticalSection(cs);
    free(cs);
    loi_thread_table[handle].used = 0;
}
#else
#include <pthread.h>

/* POSIX thread handle table for joining. */
#define LOI_THREAD_SLOTS 64

typedef struct {
    int used;
    pthread_t handle;
    int32_t result;
} LoiThread;

static LoiThread loi_thread_table[LOI_THREAD_SLOTS];

static void *loi_ffi_thread_proc(void *arg) {
    typedef int32_t (*thread_fn_t)(int32_t);
    struct thread_arg { thread_fn_t fn; int32_t arg; } *ta = (struct thread_arg *)arg;
    int32_t result = ta->fn(ta->arg);
    free(ta);
    return (void *)(intptr_t)result;
}

int32_t loi_ffi_thread_create(int32_t (*fn)(int32_t), int32_t arg) {
    for (int i = 0; i < LOI_THREAD_SLOTS; i++) {
        if (!loi_thread_table[i].used) {
            struct thread_arg *ta = malloc(sizeof(struct thread_arg));
            if (ta == NULL) return -1;
            ta->fn = fn;
            ta->arg = arg;
            pthread_t h;
            if (pthread_create(&h, NULL, loi_ffi_thread_proc, ta) != 0) {
                free(ta);
                return -1;
            }
            loi_thread_table[i].used = 1;
            loi_thread_table[i].handle = h;
            return i;
        }
    }
    return -1;
}

int32_t loi_ffi_thread_join(int32_t handle, int32_t *result_out) {
    if (handle < 0 || handle >= LOI_THREAD_SLOTS || !loi_thread_table[handle].used) {
        return -1;
    }
    pthread_t h = loi_thread_table[handle].handle;
    void *result;
    if (pthread_join(h, &result) != 0) {
        return -1;
    }
    loi_thread_table[handle].used = 0;
    if (result_out != NULL) *result_out = (int32_t)(intptr_t)result;
    return 0;
}

int32_t loi_ffi_mutex_create(void) {
    pthread_mutex_t *cs = malloc(sizeof(pthread_mutex_t));
    if (cs == NULL) return -1;
    if (pthread_mutex_init(cs, NULL) != 0) {
        free(cs);
        return -1;
    }
    for (int i = 0; i < LOI_THREAD_SLOTS; i++) {
        if (!loi_thread_table[i].used) {
            loi_thread_table[i].used = 1;
            loi_thread_table[i].handle = (pthread_t)(intptr_t)cs;
            return i;
        }
    }
    pthread_mutex_destroy(cs);
    free(cs);
    return -1;
}

void loi_ffi_mutex_lock(int32_t handle) {
    if (handle < 0 || handle >= LOI_THREAD_SLOTS || !loi_thread_table[handle].used) return;
    pthread_mutex_lock((pthread_mutex_t *)(intptr_t)loi_thread_table[handle].handle);
}

void loi_ffi_mutex_unlock(int32_t handle) {
    if (handle < 0 || handle >= LOI_THREAD_SLOTS || !loi_thread_table[handle].used) return;
    pthread_mutex_unlock((pthread_mutex_t *)(intptr_t)loi_thread_table[handle].handle);
}

void loi_ffi_mutex_destroy(int32_t handle) {
    if (handle < 0 || handle >= LOI_THREAD_SLOTS || !loi_thread_table[handle].used) return;
    pthread_mutex_destroy((pthread_mutex_t *)(intptr_t)loi_thread_table[handle].handle);
    free((pthread_mutex_t *)(intptr_t)loi_thread_table[handle].handle);
    loi_thread_table[handle].used = 0;
}
#endif

