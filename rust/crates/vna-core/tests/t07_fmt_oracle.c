/* Test executable: run the unmodified firmware formatter with typed inputs. */
#include <stdarg.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define HOST_CUSTOM_STREAM_HOOKS
#include "tests/host/stubs/hal.h"

#define _base_sequential_stream_methods \
    size_t (*write)(void *, const uint8_t *, size_t); \
    size_t (*read)(void *, uint8_t *, size_t); \
    msg_t (*put)(void *, uint8_t); \
    msg_t (*get)(void *);

struct host_vmt {
    _base_sequential_stream_methods
};
struct host_stream {
    const struct host_vmt *vmt;
};
static inline msg_t streamPut(void *ip, uint8_t byte) {
    const struct host_stream *stream = ip;
    return stream->vmt->put(ip, byte);
}

#define CHPRINTF_USE_FLOAT TRUE
#include "chprintf.c"
config_t config;

static int emit(char sep, int capacity, const char *pattern, ...) {
    char result[128];
    va_list args;
    va_start(args, pattern);
    int length = vplot_printf_sep(result, capacity, sep, pattern, args);
    va_end(args);
    if (length < 0 || length >= (int)sizeof(result)) {
        return 1;
    }
    if (capacity > 0 && result[length] != '\0') {
        return 2;
    }
    if (fputc(length, stdout) == EOF ||
        fwrite(result, 1, (size_t)length, stdout) != (size_t)length) {
        return 3;
    }
    return 0;
}

int main(void) {
    int kind;
    while ((kind = fgetc(stdin)) != EOF) {
        int comma = fgetc(stdin);
        int capacity = fgetc(stdin);
        uint32_t bits;
        int32_t width, precision;
        int format_len;
        char pattern[128];

        if (comma == EOF || capacity < 0 || capacity > 128 ||
            fread(&bits, sizeof(bits), 1, stdin) != 1 ||
            fread(&width, sizeof(width), 1, stdin) != 1 ||
            fread(&precision, sizeof(precision), 1, stdin) != 1 ||
            (format_len = fgetc(stdin)) < 0 || format_len >= (int)sizeof(pattern) ||
            fread(pattern, 1, (size_t)format_len, stdin) != (size_t)format_len) {
            return 4;
        }
        pattern[format_len] = 0;
        float number;
        memcpy(&number, &bits, sizeof(number));
        char sep = comma ? ',' : '.';
        int result;
        switch (kind) {
        case 'd': result = emit(sep, capacity, pattern, (int32_t)bits); break;
        case 'u': result = emit(sep, capacity, pattern, bits); break;
        case 'f': result = emit(sep, capacity, pattern, (double)number); break;
        case 'b': result = emit(sep, capacity, pattern, bits); break;
        case 'c': result = emit(sep, capacity, pattern, (int)bits); break;
        case 's': result = emit(sep, capacity, pattern, "NanoVNA\x1d split"); break;
        case 'n': result = emit(sep, capacity, pattern, (char *)NULL); break;
        case '*': result = emit(sep, capacity, pattern, width, precision, (double)number); break;
        case 'w': result = emit(sep, capacity, pattern, width, (int32_t)bits); break;
        case 'm': result = emit(sep, capacity, pattern, -12, 310000000u, (double)number, "Hz"); break;
        case '%': result = emit(sep, capacity, pattern); break;
        default: return 5;
        }
        if (result != 0) {
            return result;
        }
    }
    return ferror(stdin) || fflush(stdout) == EOF;
}
