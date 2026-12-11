/* Draft Embassy linker script for STM32F303xC (NanoVNA-H4).
 *
 * Source of the windows: EMBASSY-PORT-PLAN.md M1 and the retained patched
 * script (NANOVNA_STM32_F303/STM32F303xC.ld as rewritten by
 * rust/boards/build.rs:124-176). Region names flash0/flash7/ram0/ram4 are
 * kept so the retained invariants port line by line; see invariants.ld in
 * this directory and README.md for the line-by-line diff.
 *
 * Verified against the pinned cortex-m-rt 0.7.7 (L4 M1): its
 * link.x.in uses exactly .vector_table.reset_vector /
 * .vector_table.exceptions / .vector_table.interrupts, KEEP on all
 * three, a .Reset input section and .HardFaultTrampoline/.HardFault.*
 * inside .text, and PROVIDE(__pre_init = DefaultPreInit). The names
 * below now match that file; the draft previously lacked KEEP on the
 * exceptions block and the .Reset/.HardFault placement.
 */
MEMORY
{
    /* 145,408 B application window: 0x08000000..0x08023800.
       The retained script splits this as flash0 142k (STM32F303xC.ld:22)
       with flash7 moved from 0x0801C800 to 0x08023800 by build.rs:137;
       142k is 145,408 B, so the two statements agree exactly. */
    flash0  : org = 0x08000000, len = 145408
    /* Saved data: 7 x 16 KiB slots + 2 KiB config (hardware.h:191,208-213),
       0x08023800..0x08040000 = 114k. */
    flash7  : org = 0x08023800, len = 114k
    /* Main SRAM below the DFU magic word at 0x20009FFC (build.rs:130). */
    ram0    : org = 0x20000000, len = 0x9ffc
    /* CPU-only CCM RAM (STM32F303xC.ld:34). No DMA master reaches it. */
    ram4    : org = 0x10000000, len = 8k
}

REGION_ALIAS("FLASH", flash0);
REGION_ALIAS("RAM", ram0);
REGION_ALIAS("CCM", ram4);
REGION_ALIAS("CALDATA_FLASH", flash7);

/* Exception aliases, verbatim from cortex-m-rt 0.7.7 link.x.in. The
   draft relied on --gc-sections dropping .vector_table.exceptions
   (no KEEP) to hide that these were missing; with the KEEP that
   0.7.7 specifies, the aliases must exist. The bin's own strong
   DefaultHandler overrides the PROVIDE below. The EXTERN lines of
   link.x.in are omitted on purpose: they would force these aliases
   (and so cortex-m-rt's DefaultHandler_) into the P6 raw-lld probes,
   which link this script with no cortex-m-rt object present. */
PROVIDE(NonMaskableInt = DefaultHandler);
PROVIDE(MemoryManagement = DefaultHandler);
PROVIDE(BusFault = DefaultHandler);
PROVIDE(UsageFault = DefaultHandler);
PROVIDE(SecureFault = DefaultHandler);
PROVIDE(SVCall = DefaultHandler);
PROVIDE(DebugMonitor = DefaultHandler);
PROVIDE(PendSV = DefaultHandler);
PROVIDE(SysTick = DefaultHandler);
PROVIDE(DefaultHandler = DefaultHandler_);
PROVIDE(HardFault = HardFault_);

/* Stack size is the P4 output, re-derived at M6 on the full
   instrument ELF (rust/checks/size/stack/h4-embassy.toml header):
   bound.py single-MSP bound 3,352 B + 256 B margin = 3,608 B,
   8-byte aligned (plan section 3.1).  Re-derive with bound.py
   when its profile stops on a stale entry; do not edit this
   number by hand.  Override with --defsym=__stack_size__=0x....
   only for what-if links. */
PROVIDE(__stack_size__ = 0xe18);

SECTIONS
{
    .vector_table ORIGIN(flash0) :
    {
        __vector_table = .;
        LONG(__stack_end__);            /* initial MSP = aligned stack end */
        KEEP(*(.vector_table.reset_vector));
        __exceptions = .;
        KEEP(*(.vector_table.exceptions));
        __eexceptions = .;
        KEEP(*(.vector_table.interrupts));
    } > flash0

    .text :
    {
        __stext = .;
        *(.Reset);
        *(.text .text.*);
        /* cortex-m-rt 0.7.7 link.x.in: the trampoline branches to
           HardFault, so both stay inside .text close together. */
        *(.HardFaultTrampoline);
        *(.HardFault.*);
        *(.init .init.* .fini .fini.*);
        . = ALIGN(4);
        __etext = .;
    } > flash0

    .rodata :
    {
        *(.rodata .rodata.*);
    } > flash0

    /* SHT_ARM_EXIDX cannot share an output section with PROGBITS input
       under LLD, so exidx gets its own section, as in cortex-m-rt. */
    .ARM.exidx :
    {
        *(.ARM.exidx .ARM.exidx.*);
    } > flash0

    /* Single combined MSP stack at the bottom of RAM (plan section 3.1).
       It is allocated first in ram0 so __stack_base__ == 0x20000000 and a
       downward overflow leaves SRAM instead of corrupting .data/.bss. */
    .stack (NOLOAD) :
    {
        . = ALIGN(8);
        __stack_base__ = .;
        . = . + __stack_size__;
        . = ALIGN(8);
        __stack_end__ = .;
    } > ram0

    .data :
    {
        . = ALIGN(4);
        __sdata = .;
        *(.data .data.*);
        . = ALIGN(4);
        __edata = .;
    } > ram0 AT > flash0
    __sidata = LOADADDR(.data);

    .bss (NOLOAD) :
    {
        . = ALIGN(4);
        __sbss = .;
        *(.bss .bss.*);
        *(COMMON);
        . = ALIGN(4);
        __ebss = .;
    } > ram0

    .uninit (NOLOAD) :
    {
        . = ALIGN(4);
        *(.uninit .uninit.*);
        . = ALIGN(4);
    } > ram0

    /* First free main-SRAM address above every static allocation. The
       retained ChibiOS rules define the same symbol after their RAM data
       (rules_data.ld __ram0_free__); size-report reads it. */
    __ram0_free__ = ALIGN(., 4);
    __ram0_end__ = ORIGIN(ram0) + LENGTH(ram0);

    /* CCM holds GRAPH and nothing else. The first wildcard takes the one
       sanctioned input section; the second captures anything else that
       claims a .ccmram* section so invariants.ld can reject it instead of
       orphan placement silently landing it in main SRAM. NOLOAD: no flash
       LMA is spent; the assembly __pre_init zeroes __ccmram_start__..end
       (L4 M1; GRAPH is all-zero, FEASIBILITY.md section 3.4). */
    .ccmram (NOLOAD) :
    {
        . = ALIGN(4);
        __ccmram_start__ = .;
        *(.ccmram.graph);
        /* Raw end before alignment padding (GRAPH is 8,062 B, so the
           aligned end is 8,064): invariants.ld asserts the raw span
           is exactly GRAPH, which an aligned symbol cannot express. */
        __ccmram_graph_raw_end__ = .;
        . = ALIGN(4);
        __ccmram_graph_end__ = .;
        *(.ccmram .ccmram.*);
        . = ALIGN(4);
        __ccmram_end__ = .;
    } > ram4

    /* Saved-data window marker, as retained STM32F303xC.ld:92-95. */
    .calsave (NOLOAD) : ALIGN(4)
    {
        *(.calsave)
    } > CALDATA_FLASH

    /DISCARD/ :
    {
        /* The target unwinds through .ARM.exidx, not DWARF .eh_frame. */
        *(.eh_frame .eh_frame.*);
    }
}

/* cortex-m-rt names for the same stack bounds. */
_stack_start = __stack_end__;

/* Aliases so the current rust/checks/size-report (which reads
   __process_stack_* / __main_stack_* when __ram0_free__ exists) can read
   an Embassy ELF before L1/L9 add provenance output: the single MSP
   stack is reported as MSP and PSP is zero. Remove when size-report
   learns __stack_base__/__stack_end__ natively. */
__main_stack_base__ = __stack_base__;
__main_stack_end__ = __stack_end__;
__process_stack_base__ = __stack_end__;
__process_stack_end__ = __stack_end__;

/* Heap bounds for cortex-m-rt style consumers; no heap is allocated. */
__sheap = __ram0_free__;
__eheap = __ram0_end__;

/* cortex-m-rt 0.7.7 Reset calls __pre_init before RAM init. The board
   library defines the real stackless hook (src/lib.rs: stack paint +
   CCM zero, plan M1); this PROVIDE is cortex-m-rt's own fallback and
   only takes effect in links without the board library (P6 probes). */
PROVIDE(__pre_init = DefaultPreInit);

/* The stm32-metapac device.x (weak DefaultHandler aliases for every
   F303 interrupt) and the Reset entry point are passed by build.rs as
   bin link args, not INCLUDEd here: the P6 negative probes link this
   script with raw rust-lld and no Cargo link-search path, so an
   INCLUDE would fail there for a missing file instead of for the
   layout violation under test. Checked against cortex-m-rt 0.7.7 (W1). */

INCLUDE invariants.ld
