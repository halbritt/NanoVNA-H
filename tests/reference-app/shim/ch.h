/* ChibiOS/RT 4.0.0 names for the whole-application host oracle (T12a).
 *
 * The firmware includes "ch.h"; on the device that is ChibiOS. This file gives
 * the same names with the device's values. It defines only ChibiOS names
 * (README, "Macro rule"). The configuration comes from the firmware's own
 * chconf.h, as on the device. Values and expressions are copied from the
 * ChibiOS tree in ChibiOS.7z at cb6427c (os/rt/include, os/common/ports/ARMCMx).
 *
 * One deliberate change: MS2ST and US2ST use 999U/1000U where ChibiOS has
 * 999UL/1000UL. unsigned long is 32 bits on ARM and 64 bits on x86-64; with
 * U the sum wraps at 32 bits on the host too, as it does on the device.
 *
 * The functions are defined in glue/app.c. They are the hook points of the
 * cooperative scheduler in glue/os.c. */
#ifndef REFAPP_SHIM_CH_H
#define REFAPP_SHIM_CH_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "chconf.h"

#if !defined(FALSE)
#define FALSE 0
#endif
#if !defined(TRUE)
#define TRUE 1
#endif

#if CH_CFG_ST_RESOLUTION != 32
#error "the host oracle models a 32-bit system time only"
#endif

/* os/common/ports/ARMCMx/compilers/GCC/chtypes.h */
typedef uint32_t rtcnt_t;
typedef uint64_t rttime_t;
typedef uint32_t syssts_t;
typedef uint8_t tmode_t;
typedef uint8_t tstate_t;
typedef uint8_t trefs_t;
typedef uint8_t tslices_t;
typedef uint32_t tprio_t;
typedef int32_t msg_t;
typedef int32_t eventid_t;
typedef uint32_t eventmask_t;
typedef uint32_t eventflags_t;
typedef int32_t cnt_t;
typedef uint32_t ucnt_t;
/* os/rt/include/chsystypes.h */
typedef uint32_t systime_t;

/* Threads are opaque to the firmware; glue/app.c completes the type. */
typedef struct ch_thread thread_t;

/* os/rt/include/chschd.h: a queue of waiting threads. The host keeps the
 * waiting thread numbers in the queue object itself. */
typedef struct ch_threads_queue {
  uint32_t count;
  uint32_t waiter[2];
} threads_queue_t;

/* os/rt/include/chschd.h */
#define MSG_OK (msg_t)0
#define MSG_TIMEOUT (msg_t)-1
#define MSG_RESET (msg_t)-2
#define NOPRIO (tprio_t)0
#define IDLEPRIO (tprio_t)1
#define LOWPRIO (tprio_t)2
#define NORMALPRIO (tprio_t)128
#define HIGHPRIO (tprio_t)255

/* os/rt/include/chvt.h */
#define TIME_IMMEDIATE ((systime_t)0)
#define TIME_INFINITE ((systime_t)-1)
#define S2ST(sec) ((systime_t)((uint32_t)(sec) * (uint32_t)CH_CFG_ST_FREQUENCY))
#define MS2ST(msec) \
  ((systime_t)(((((uint32_t)(msec)) * ((uint32_t)CH_CFG_ST_FREQUENCY)) + 999U) / 1000U))
#define US2ST(usec) \
  ((systime_t)(((((uint32_t)(usec)) * ((uint32_t)CH_CFG_ST_FREQUENCY)) + 999999U) / 1000000U))

/* os/rt/include/chthreads.h and the ARMv6-M port. The working area is kept
 * (the firmware declares it) but the host runs each thread on its own stack. */
typedef struct { uint8_t a[8]; } stkalign_t;
#define THD_WORKING_AREA(s, n) stkalign_t s[((n) + sizeof(stkalign_t) - 1) / sizeof(stkalign_t)]
#define THD_FUNCTION(tname, arg) void tname(void *arg)
typedef void (*tfunc_t)(void *p);
#define chThdSleepSeconds(sec) chThdSleep(S2ST(sec))
#define chThdSleepMilliseconds(msec) chThdSleep(MS2ST(msec))
#define chThdSleepMicroseconds(usec) chThdSleep(US2ST(usec))

void chSysInit(void);
systime_t chVTGetSystemTimeX(void);
void chThdSleep(systime_t time);
thread_t *chThdCreateStatic(void *wsp, size_t size, tprio_t prio, tfunc_t pf, void *arg);
thread_t *chThdGetSelfX(void);
void chRegSetThreadName(const char *name);

/* os/hal/osal/rt/osal.h */
void osalSysLock(void);
void osalSysUnlock(void);
void osalThreadQueueObjectInit(threads_queue_t *tqp);
msg_t osalThreadEnqueueTimeoutS(threads_queue_t *tqp, systime_t timeout);
void osalThreadDequeueNextI(threads_queue_t *tqp, msg_t msg);
void osalOsRescheduleS(void);

#endif
