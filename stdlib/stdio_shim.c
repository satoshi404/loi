/* Deterministic stdio byte I/O for stdlib/stdio.loi.
 *
 * Build a Loi program that imports the library with:
 *   loi build main.loi -o main --c-source stdlib/stdio_shim.c
 *
 * The declarations mirror the `extern flow`s in stdlib/stdio.loi. Using stdio
 * throughout keeps this shim compatible with the compiler's `print` and
 * `printf` output; do not mix it with the raw descriptor helpers in the os or
 * net shims on the same stream.
 */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
static void loi_stdio_binary(void) {
    static int initialized = 0;
    if (initialized) {
        return;
    }
    initialized = 1;
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
    _setmode(_fileno(stderr), _O_BINARY);
}
#else
static void loi_stdio_binary(void) {}
#endif

typedef struct {
    void* data;
    size_t len;
} LoiSlice;

int64_t loi_stdio_read_exact(LoiSlice* data) {
    loi_stdio_binary();
    if (data == NULL || (data->len > 0 && data->data == NULL)) {
        return -1;
    }
    size_t total = 0;
    while (total < data->len) {
        size_t got = fread((char*)data->data + total, 1, data->len - total, stdin);
        total += got;
        if (got == 0) {
            return ferror(stdin) ? -1 : (int64_t)total;
        }
    }
    return (int64_t)total;
}

int64_t loi_stdio_write_all(LoiSlice data) {
    loi_stdio_binary();
    if (data.len > 0 && data.data == NULL) {
        return -1;
    }
    size_t total = 0;
    while (total < data.len) {
        size_t put = fwrite((const char*)data.data + total, 1, data.len - total, stdout);
        total += put;
        if (put == 0) {
            return ferror(stdout) ? -1 : (int64_t)total;
        }
    }
    return (int64_t)total;
}

void loi_stdio_flush(void) {
    loi_stdio_binary();
    (void)fflush(stdout);
}
