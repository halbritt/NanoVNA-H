/* ChibiOS streams chprintf.h (os/hal/lib/streams/chprintf.h in ChibiOS.7z at
 * cb6427c): the same declarations. The firmware's own chprintf.c implements
 * them. CHPRINTF_USE_FLOAT comes from the firmware's chconf.h (TRUE at line
 * 527); this header does not give it a default, so a missing chconf.h is an
 * error instead of a silent FALSE. */
#ifndef REFAPP_SHIM_CHPRINTF_H
#define REFAPP_SHIM_CHPRINTF_H

#include <stdarg.h>

#if !defined(CHPRINTF_USE_FLOAT)
#error "CHPRINTF_USE_FLOAT is not defined: chconf.h was not read"
#endif

int chvprintf(BaseSequentialStream *chp, const char *fmt, va_list ap);
int chprintf(BaseSequentialStream *chp, const char *fmt, ...);
int chsnprintf(char *str, size_t size, const char *fmt, ...);

#endif
