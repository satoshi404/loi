/* Process spawning with captured output for stdlib/process.loi.
 *
 * Build a Loi program that imports the library with:
 *   loi build main.loi -o main --c-source stdlib/process_shim.c
 *
 * The declarations mirror the `extern flow`s in stdlib/process.loi. A child runs
 * through /bin/sh -c; stdlib/process.loi builds that command with shell-safe
 * quoting from an explicit program and argument list. stdout and stderr are
 * redirected to temporary files before exec, so a child that writes a lot to
 * either stream cannot deadlock the parent while it waits.
 */
#define _POSIX_C_SOURCE 200809L

#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <io.h>
#else
#include <sys/types.h>
#include <sys/wait.h>
#include <unistd.h>
#endif

typedef struct {
    void* data;
    size_t len;
} LoiSlice;

#define LOI_PROCESS_SLOTS 64

typedef struct {
    int used;
    char* out;
    size_t out_len;
    char* err;
    size_t err_len;
    int32_t status;
} LoiProcess;

static LoiProcess loi_process_table[LOI_PROCESS_SLOTS];

static char* loi_process_temp_cstr(LoiSlice slice) {
    if (slice.len > 0 && slice.data == NULL) {
        return NULL;
    }
    char* text = (char*)malloc(slice.len + 1);
    if (text == NULL) {
        return NULL;
    }
    if (slice.len > 0) {
        memcpy(text, slice.data, slice.len);
    }
    text[slice.len] = '\0';
    return text;
}

static int loi_process_slurp(FILE* file, char** out, size_t* out_len) {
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
    char* buffer = (char*)malloc(len);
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

static LoiProcess* loi_process_slot(int32_t handle) {
    if (handle <= 0 || (size_t)handle > LOI_PROCESS_SLOTS) {
        return NULL;
    }
    LoiProcess* slot = &loi_process_table[handle - 1];
    return slot->used ? slot : NULL;
}

#ifdef _WIN32
static void loi_process_append_win_arg(char** buffer, size_t* length, size_t* capacity, const char* arg) {
    size_t arg_len = strlen(arg);
    size_t needed = *length + arg_len * 2 + 8;
    if (needed > *capacity) {
        size_t next = needed < 64 ? 64 : needed * 2;
        char* grown = (char*)realloc(*buffer, next);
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

/* Parse the single-quoted command produced by `spawn_args` into argv. */
static int loi_process_parse_command(const char* command, char*** argv_out, size_t* argc_out) {
    char** argv = NULL;
    size_t argc = 0;
    size_t capacity = 0;
    const char* p = command;
    while (*p != '\0') {
        while (*p == ' ' || *p == '\t') {
            p++;
        }
        if (*p == '\0') {
            break;
        }
        size_t length = 0;
        size_t cap = 32;
        char* token = (char*)malloc(cap);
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
                char* grown = (char*)realloc(token, cap);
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
            char** grown = (char**)realloc(argv, next * sizeof(char*));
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

static char* loi_process_read_handle(HANDLE handle, size_t* out_len) {
    LARGE_INTEGER size;
    if (!GetFileSizeEx(handle, &size) || size.QuadPart < 0) {
        return NULL;
    }
    *out_len = (size_t)size.QuadPart;
    if (*out_len == 0) {
        return NULL;
    }
    char* data = (char*)malloc(*out_len);
    if (data == NULL) {
        return NULL;
    }
    LARGE_INTEGER zero;
    zero.QuadPart = 0;
    SetFilePointerEx(handle, zero, NULL, FILE_BEGIN);
    DWORD total = 0;
    while (total < (DWORD)*out_len) {
        DWORD got = 0;
        if (!ReadFile(handle, data + total, (DWORD)*out_len - total, &got, NULL) || got == 0) {
            break;
        }
        total += got;
    }
    *out_len = total;
    return data;
}

static FILE* loi_process_temp_file(char* path, DWORD path_len) {
    if (GetTempPathA(path_len, path) == 0) {
        return NULL;
    }
    if (GetTempFileNameA(path, "loi", 0, path) == 0) {
        return NULL;
    }
    return fopen(path, "w+b");
}

int32_t loi_process_spawn(LoiSlice command) {
    char* text = loi_process_temp_cstr(command);
    if (text == NULL) {
        return -1;
    }
    char** argv = NULL;
    size_t argc = 0;
    if (loi_process_parse_command(text, &argv, &argc) != 0) {
        free(text);
        return -1;
    }
    free(text);

    char* cmdline = NULL;
    size_t cmd_len = 0;
    size_t cmd_cap = 0;
    for (size_t i = 0; i < argc; ++i) {
        loi_process_append_win_arg(&cmdline, &cmd_len, &cmd_cap, argv[i]);
    }
    if (cmdline == NULL) {
        for (size_t i = 0; i < argc; ++i) free(argv[i]);
        free(argv);
        return -1;
    }

    char out_path[MAX_PATH];
    char err_path[MAX_PATH];
    FILE* out_file = loi_process_temp_file(out_path, MAX_PATH);
    FILE* err_file = loi_process_temp_file(err_path, MAX_PATH);
    if (out_file == NULL || err_file == NULL) {
        if (out_file) fclose(out_file);
        if (err_file) fclose(err_file);
        for (size_t i = 0; i < argc; ++i) free(argv[i]);
        free(argv);
        free(cmdline);
        return -1;
    }
    fflush(out_file);
    fflush(err_file);

    SECURITY_ATTRIBUTES sa;
    sa.nLength = sizeof(sa);
    sa.lpSecurityDescriptor = NULL;
    sa.bInheritHandle = TRUE;
    HANDLE out_handle = CreateFileA(out_path, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, &sa, OPEN_EXISTING, FILE_ATTRIBUTE_TEMPORARY, NULL);
    HANDLE err_handle = CreateFileA(err_path, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, &sa, OPEN_EXISTING, FILE_ATTRIBUTE_TEMPORARY, NULL);
    HANDLE nul_handle = CreateFileA("NUL", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, &sa, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    if (out_handle == INVALID_HANDLE_VALUE || err_handle == INVALID_HANDLE_VALUE || nul_handle == INVALID_HANDLE_VALUE) {
        if (out_handle != INVALID_HANDLE_VALUE) CloseHandle(out_handle);
        if (err_handle != INVALID_HANDLE_VALUE) CloseHandle(err_handle);
        if (nul_handle != INVALID_HANDLE_VALUE) CloseHandle(nul_handle);
        fclose(out_file);
        fclose(err_file);
        _unlink(out_path);
        _unlink(err_path);
        for (size_t i = 0; i < argc; ++i) free(argv[i]);
        free(argv);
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
    BOOL started = CreateProcessA(argv[0], cmdline, NULL, NULL, TRUE, CREATE_NO_WINDOW, NULL, NULL, &si, &pi);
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
    for (size_t i = 0; i < argc; ++i) free(argv[i]);
    free(argv);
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
    char* out = loi_process_read_handle(out_handle, &out_len);
    char* err = loi_process_read_handle(err_handle, &err_len);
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
    LoiProcess* slot = &loi_process_table[handle - 1];
    slot->used = 1;
    slot->out = out;
    slot->out_len = out_len;
    slot->err = err;
    slot->err_len = err_len;
    slot->status = (int32_t)exit_code;
    return handle;
}
#else
int32_t loi_process_spawn(LoiSlice command) {
    char* text = loi_process_temp_cstr(command);
    if (text == NULL) {
        return -1;
    }
    FILE* out_file = tmpfile();
    FILE* err_file = tmpfile();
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
        execl("/bin/sh", "sh", "-c", text, (char*)NULL);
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

    char* out = NULL;
    char* err = NULL;
    size_t out_len = 0;
    size_t err_len = 0;
    int ok = loi_process_slurp(out_file, &out, &out_len) == 0 &&
             loi_process_slurp(err_file, &err, &err_len) == 0;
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

    LoiProcess* slot = &loi_process_table[handle - 1];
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

int64_t loi_process_output_len(int32_t handle, int32_t which) {
    LoiProcess* slot = loi_process_slot(handle);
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

int64_t loi_process_read_output(int32_t handle, int32_t which, LoiSlice* data) {
    LoiProcess* slot = loi_process_slot(handle);
    if (slot == NULL || data == NULL || (data->len > 0 && data->data == NULL)) {
        return -1;
    }
    const char* source = NULL;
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
    size_t count = source_len < data->len ? source_len : data->len;
    if (count > 0) {
        memcpy(data->data, source, count);
    }
    return (int64_t)source_len;
}

int32_t loi_process_exit_code(int32_t handle) {
    LoiProcess* slot = loi_process_slot(handle);
    return slot == NULL ? -1 : slot->status;
}

void loi_process_release(int32_t handle) {
    LoiProcess* slot = loi_process_slot(handle);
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
