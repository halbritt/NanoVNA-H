/* Scheduler interface for glue/runner.c (host flags only; not part of the
 * ABI boundary, which is bridge.h). */
#ifndef REFAPP_OS_H
#define REFAPP_OS_H

#include <stddef.h>
#include <stdint.h>

#include "bridge.h"

#define OS_STOP_TIME 1     /* reached the requested tick */
#define OS_STOP_CONSOLE 2  /* a thread waits for console bytes that have not arrived */
#define OS_STOP_DEADLOCK 3 /* every thread blocked and no event left */
#define OS_STOP_LIMIT 4    /* the switch limit is reached */
#define OS_STOP_EVENT 5    /* a firmware thread called os_stop_here */

void os_init(void);
/* Run threads and interrupts up to tick `until` (UINT64_MAX: no limit). */
int os_run(uint64_t until, int stop_at_console_wait);
/* At most n hand-offs to a firmware thread in the whole run; then os_run
 * returns OS_STOP_LIMIT and runs nothing more. */
void os_set_switch_limit(uint64_t n);
/* Console bytes arrived (USB interrupt): wake the reader and any __WFI. */
void os_console_arrived(void);
/* Called by a firmware thread at a firmware event: os_run returns OS_STOP_EVENT
 * with the thread left ready at this point. The next os_run picks the
 * highest-priority ready thread, as an interrupt at this instruction would. */
void os_stop_here(void);
uint64_t os_ticks(void);
void os_describe(char *out, size_t n);
/* Provided by runner.c: record a failure in the outputs before exit. */
void os_on_failure(const char *what);

#endif
