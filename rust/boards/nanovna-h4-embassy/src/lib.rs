//! Draft Embassy board library for NanoVNA-H4 (STM32F303xC).
//!
//! This skeleton fixes only the layout-bearing statics and their linker
//! sections, so the P6 negative tests (`rust/checks/storage-boundary-embassy`)
//! and the P3 slice have real call shapes to bind to. All driver bodies
//! are later lanes (L4 clocks/flash/system, L5 transport, L6 audio/I2C,
//! L7 panel/analog, L8 storage). Nothing here is a production entrypoint;
//! the retained `nanovna-h4` package is untouched.
#![no_std]

#[cfg(all(feature = "instrument", target_arch = "arm"))]
pub mod stubs;

/// M3 audio/I2C modules (L6): I2S2+DMA1_CH4 and the I2C1 v2 port.
#[cfg(target_arch = "arm")]
pub mod audio;
/// M1 platform modules (L4): clocks/TIM2/NVIC, flash, RTC and system/DFU.
/// ARM-only because they name `embassy_stm32` and F303 registers; the
/// host build keeps compiling for the P1 probe test.
/// M2 transport (L5): SPSC rings compile on the host too, so the
/// P1 and endpoint board tests can use the same ring, serial and
/// `embassy-usb` config code as the firmware. The ARM-only parts
/// (TIM7 tasks, foreground waits) are gated inside the modules.
pub mod ring;
pub mod usb;
pub mod usart;
#[cfg(target_arch = "arm")]
pub mod clock;
#[cfg(target_arch = "arm")]
pub mod gpio;
#[cfg(target_arch = "arm")]
pub mod spi;
/// M5 storage (L8): scoped SdDisk over Spi1Dma + RTC fattime.
#[cfg(target_arch = "arm")]
pub mod sd;
#[cfg(target_arch = "arm")]
pub mod adc;
#[cfg(target_arch = "arm")]
pub mod dac;
#[cfg(target_arch = "arm")]
pub mod exti;
#[cfg(all(target_arch = "arm", feature = "size-probe"))]
pub mod probe;
#[cfg(target_arch = "arm")]
pub mod flash;
#[cfg(target_arch = "arm")]
pub mod i2c;
#[cfg(target_arch = "arm")]
pub mod rtc;
#[cfg(target_arch = "arm")]
pub mod system;
/// M8 items 5-6 diagnostic image support (DWT counters, `latdbg`
/// board hook). Absent from every production feature set.
#[cfg(all(target_arch = "arm", feature = "diagnostic"))]
pub mod diag;

/// The 8,062 B plot state (`vna_app::Graph`, retained at
/// `rust/boards/nanovna-h/instrument.rs:121`). In the Embassy image it is
/// the sole resident of `.ccmram`. With the `instrument` feature this is
/// the real `Graph` static; without it, a same-size byte stand-in keeps
/// the P6 linker cases binding to the same section and symbol. The type
/// is all-zero (`Graph::zeroed()`), so the NOLOAD section only needs the
/// `__pre_init` zero loop, never a flash image.
#[cfg(feature = "instrument")]
#[unsafe(link_section = ".ccmram.graph")]
#[unsafe(no_mangle)]
pub static mut GRAPH: vna_app::Graph<vna_core::plot::H4, { vna_core::storage::H4_POINTS }> =
    vna_app::Graph::zeroed();

#[cfg(not(feature = "instrument"))]
#[unsafe(link_section = ".ccmram.graph")]
#[unsafe(no_mangle)]
pub static mut GRAPH: [u8; 8062] = [0; 8062];

/// 4 KiB SPI workspace. DMA-reachable, so it stays in main SRAM `.bss`;
/// `invariants.ld` rejects any other placement and requires word
/// alignment, hence the `u32` element type. Retained twin:
/// `rust/boards/retained.rs:104`.
#[unsafe(no_mangle)]
pub static mut spi_buffer: [u32; 1024] = [0; 1024];

/// Fallback `config` image for non-instrument links, so the ADC
/// port's `config._vbat_offset` read (adc.rs) resolves exactly as
/// the retained non-instrument image resolves it
/// (`rust/boards/retained.rs` `initial_config`, offset 450 at byte
/// 24). The instrument link defines `config` as the T13_APP alias
/// in main_arm.rs instead.
#[cfg(all(target_arch = "arm", not(feature = "instrument")))]
#[unsafe(no_mangle)]
pub static mut config: [u8; 116] = {
    let mut b = [0u8; 116];
    b[20] = 0x10;
    b[24] = 450_u16.to_le_bytes()[0];
    b[25] = 450_u16.to_le_bytes()[1];
    b
};

/// 384 B I2S DMA double buffer (2 x 48 x u32), the plan M3
/// `[[u32; 48]; 2]` shape. Retained twin:
/// `rust/backend/board_glue.c:18`. Owned by DMA1 CH4 (src/audio.rs);
/// stays in main SRAM `.bss`, never CCM (invariants.ld).
#[unsafe(no_mangle)]
pub static mut audio_dma: [[u32; 48]; 2] = [[0; 48]; 2];

// Stackless assembly `__pre_init` (plan M1). cortex-m-rt 0.7.7 `Reset`
// calls it with `bl` before any RAM init and before anything has used
// the stack, so SP is still the vector-table value (`__stack_end__`).
// Registers and linker addresses only: no stack writes, no calls.
// Paints [__stack_base__, SP) with 0x5555_5555 (the high-water check
// the retained harness reads, plan section 3.1), then zeroes the
// linker CCM range (GRAPH is all-zero and .ccmram is NOLOAD, so no
// flash image exists for it), and returns directly to Reset via LR.
#[cfg(target_arch = "arm")]
core::arch::global_asm!(
    ".section .text.__pre_init,\"ax\"",
    ".global __pre_init",
    ".type __pre_init,%function",
    ".thumb_func",
    "__pre_init:",
    "ldr r0, =__stack_base__",
    "mov r1, sp",
    "ldr r2, =0x55555555",
    "0: cmp r0, r1",
    "bhs 1f",
    "str r2, [r0], #4",
    "b 0b",
    "1: ldr r0, =__ccmram_start__",
    "ldr r1, =__ccmram_end__",
    "movs r2, #0",
    "2: cmp r0, r1",
    "bhs 3f",
    "str r2, [r0], #4",
    "b 2b",
    "3: bx lr",
);
