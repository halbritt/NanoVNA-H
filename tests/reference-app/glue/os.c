/* Cooperative two-thread scheduler and virtual time (T12a host oracle).
 *
 * The firmware's main() and Thread1 each run on a host thread, but only one
 * thread of the program runs at any time: the scheduler hands a baton to one
 * firmware thread and waits until that thread reaches a hook point (sleep,
 * __WFI, a queue wait, a reschedule, a console read with too few bytes). The
 * hand-off order depends only on virtual time and priorities, never on the
 * host's thread scheduling. README, "Two threads and virtual time".
 *
 * Interrupt handlers (the I2S block handler) run in the scheduler's context
 * between thread runs. Virtual time advances only when every firmware thread
 * is blocked, to the next event: a sleep deadline or an audio block. At one
 * tick the order is: sleep deadlines (thread number order), the audio block,
 * then __WFI wake-ups.
 *
 * Host flags; no firmware header (bridge.h only). */
#include "os.h"

#include <pthread.h>
#include <semaphore.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define MAX_THREADS 2
#define AUDIO_BLOCK_TICKS 25u     /* 48 frames at 192 kHz = 250 us (nanovna.h:129,134) */
#define ST_TIMEDELTA 2u           /* CH_CFG_ST_TIMEDELTA, chconf.h:61 */
#define SPIN_LIMIT 50000000u      /* system-time reads without blocking */

#define ST_NEW 0
#define ST_READY 1
#define ST_RUNNING 2
#define ST_SLEEP 3
#define ST_WFI 4
#define ST_SUSPENDED 5
#define ST_CONSOLE 6

static const char *const state_name[] = {"new", "ready", "running", "sleep", "wfi", "suspended", "console"};

typedef struct {
  pthread_t pt;
  sem_t go;
  int state;
  uint32_t prio;
  uint64_t wake;
  int32_t msg;
  uint32_t lock;
  void (*fn)(void *);
  void *arg;
} os_thread;

static os_thread th[MAX_THREADS];
static uint32_t nthreads;
static int current = -1; /* -1: scheduler or interrupt context */
static sem_t sched_go;
static uint64_t now;
static int audio_on;
static uint64_t audio_next;
static uint32_t audio_half;
static uint64_t audio_blocks;
static uint64_t spin;
static uint64_t switches;
static uint64_t switch_limit = UINT64_MAX;

static void die(const char *what) {
  fflush(stdout);
  fprintf(stderr, "refapp: %s (tick %llu, thread %d)\n", what, (unsigned long long)now, current);
  os_on_failure(what);
  exit(3);
}

void os_fail(const uint8_t *message) { die((const char *)message); }

static os_thread *self(const char *api) {
  if (current < 0) {
    char m[160];
    snprintf(m, sizeof m, "%s called in interrupt context", api);
    die(m);
  }
  return &th[current];
}

/* Hand the baton back to the scheduler and wait until it is returned. */
static void block(os_thread *t, int state) {
  int me = current;
  t->state = state;
  spin = 0;
  switches++;
  if (sem_post(&sched_go) != 0) die("sem_post");
  while (sem_wait(&t->go) != 0) {}
  current = me;
  t->state = ST_RUNNING;
}

static void *thread_entry(void *p) {
  os_thread *t = p;
  while (sem_wait(&t->go) != 0) {}
  current = (int)(t - th);
  t->state = ST_RUNNING;
  t->fn(t->arg);
  die("a firmware thread returned");
  return NULL;
}

uint32_t os_now(void) {
  if (current >= 0 && ++spin > SPIN_LIMIT) die("a thread reads the system time without ever blocking");
  return (uint32_t)now;
}

uint32_t os_current(void) { return current < 0 ? OS_CONTEXT_INTERRUPT : (uint32_t)current; }

uint32_t os_create_thread(void (*fn)(void *), void *arg, uint32_t prio) {
  if (nthreads == MAX_THREADS) die("too many threads");
  os_thread *t = &th[nthreads];
  memset(t, 0, sizeof *t);
  t->fn = fn;
  t->arg = arg;
  t->prio = prio;
  t->state = ST_READY;
  if (sem_init(&t->go, 0, 0) != 0) die("sem_init");
  pthread_attr_t a;
  pthread_attr_init(&a);
  pthread_attr_setstacksize(&a, 16u << 20);
  if (pthread_create(&t->pt, &a, thread_entry, t) != 0) die("pthread_create");
  pthread_attr_destroy(&a);
  return nthreads++;
}

void os_sleep(uint32_t ticks) {
  os_thread *t = self("chThdSleep");
  if (t->lock) die("chThdSleep with the system lock held");
  if (ticks == OS_SLEEP_FOREVER) {
    t->wake = UINT64_MAX;
  } else {
    /* chVTDoSetI raises a delay below CH_CFG_ST_TIMEDELTA to it. */
    t->wake = now + (ticks < ST_TIMEDELTA ? ST_TIMEDELTA : ticks);
  }
  block(t, ST_SLEEP);
}

void os_wfi(void) {
  os_thread *t = self("__WFI");
  if (t->lock) die("__WFI with the system lock held");
  block(t, ST_WFI);
}

int32_t os_suspend(void) {
  os_thread *t = self("osalThreadEnqueueTimeoutS");
  if (t->lock != 1) die("osalThreadEnqueueTimeoutS outside the system lock");
  block(t, ST_SUSPENDED);
  return t->msg;
}

void os_resume(uint32_t n, int32_t msg) {
  if (n >= nthreads || th[n].state != ST_SUSPENDED) die("os_resume: thread is not waiting");
  if (current >= 0 && th[current].lock == 0) die("osalThreadDequeueNextI outside the system lock");
  th[n].msg = msg;
  th[n].state = ST_READY;
}

void os_reschedule(void) {
  os_thread *t = self("osalOsRescheduleS");
  if (t->lock == 0) die("osalOsRescheduleS outside the system lock");
  for (uint32_t i = 0; i < nthreads; i++)
    if (th[i].state == ST_READY && th[i].prio > t->prio) {
      block(t, ST_READY);
      return;
    }
}

void os_lock(void) {
  if (current >= 0) th[current].lock++;
}

void os_unlock(void) {
  if (current < 0) return;
  if (th[current].lock == 0) die("osalSysUnlock without the lock");
  th[current].lock--;
}

size_t os_console_read(uint8_t *buf, size_t n) {
  os_thread *t = self("console read");
  if (t->lock) die("console read with the system lock held");
  size_t got = 0;
  for (;;) {
    got += bus_console_take(buf + got, n - got);
    if (got == n) return n;
    block(t, ST_CONSOLE);
  }
}

void os_audio_start(void) {
  if (audio_on) return;
  audio_on = 1;
  audio_half = 0;
  audio_next = now + AUDIO_BLOCK_TICKS;
}

/* ---- scheduler side ---- */

static int stop_event;

void os_stop_here(void) {
  os_thread *t = self("os_stop_here");
  if (t->lock) die("os_stop_here inside the system lock");
  stop_event = 1;
  block(t, ST_READY);
}

void os_console_arrived(void) {
  for (uint32_t i = 0; i < nthreads; i++)
    if (th[i].state == ST_CONSOLE || th[i].state == ST_WFI) th[i].state = ST_READY; /* USB interrupt */
}

static int pick_ready(void) {
  int best = -1;
  for (uint32_t i = 0; i < nthreads; i++)
    if (th[i].state == ST_READY && (best < 0 || th[i].prio > th[best].prio)) best = (int)i;
  return best;
}

static void run_thread(int i) {
  current = i;
  th[i].state = ST_RUNNING;
  if (sem_post(&th[i].go) != 0) die("sem_post");
  while (sem_wait(&sched_go) != 0) {}
  current = -1;
}

static int console_waiting(void) {
  for (uint32_t i = 0; i < nthreads; i++)
    if (th[i].state == ST_CONSOLE) return 1;
  return 0;
}

int os_run(uint64_t until, int stop_at_console_wait) {
  for (;;) {
    if (stop_at_console_wait && console_waiting()) return OS_STOP_CONSOLE;
    int i = pick_ready();
    if (i >= 0) {
      if (switches >= switch_limit) return OS_STOP_LIMIT;
      run_thread(i);
      if (stop_event) {
        stop_event = 0;
        return OS_STOP_EVENT;
      }
      continue;
    }
    uint64_t next = UINT64_MAX;
    for (uint32_t k = 0; k < nthreads; k++)
      if (th[k].state == ST_SLEEP && th[k].wake < next) next = th[k].wake;
    if (audio_on && audio_next < next) next = audio_next;
    if (next > until) {
      if (until == UINT64_MAX) return OS_STOP_DEADLOCK;
      now = until;
      return OS_STOP_TIME;
    }
    now = next;
    int irq = 0;
    for (uint32_t k = 0; k < nthreads; k++)
      if (th[k].state == ST_SLEEP && th[k].wake <= now) {
        th[k].state = ST_READY;
        irq = 1;
      }
    if (audio_on && audio_next == now) {
      app_audio_interrupt(audio_half);
      audio_half ^= 1u;
      audio_next += AUDIO_BLOCK_TICKS;
      audio_blocks++;
      irq = 1;
    }
    if (irq)
      for (uint32_t k = 0; k < nthreads; k++)
        if (th[k].state == ST_WFI) th[k].state = ST_READY;
  }
}

void os_set_switch_limit(uint64_t n) { switch_limit = n; }

void os_init(void) {
  if (sem_init(&sched_go, 0, 0) != 0) die("sem_init");
}

uint64_t os_ticks(void) { return now; }

void os_describe(char *out, size_t n) {
  size_t k = (size_t)snprintf(out, n, "tick=%llu audio_blocks=%llu switches=%llu",
                              (unsigned long long)now, (unsigned long long)audio_blocks,
                              (unsigned long long)switches);
  for (uint32_t i = 0; i < nthreads && k < n; i++)
    k += (size_t)snprintf(out + k, n - k, " thread%u=%s", (unsigned)i, state_name[th[i].state]);
}
