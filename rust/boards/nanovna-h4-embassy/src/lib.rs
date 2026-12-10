//! Draft Embassy board library for NanoVNA-H4 (STM32F303xC).
//!
//! This skeleton fixes only the layout-bearing statics and their linker
//! sections, so the P6 negative tests (`rust/checks/storage-boundary-embassy`)
//! and the P3 slice have real call shapes to bind to. All driver bodies
//! are later lanes (L4 clocks/flash/system, L5 transport, L6 audio/I2C,
//! L7 panel/analog, L8 storage). Nothing here is a production entrypoint;
//! the retained `nanovna-h4` package is untouched.
#![no_std]

/// The 8,062 B plot state (`vna_app::Graph`, retained at
/// `rust/boards/nanovna-h/instrument.rs:121`). In the Embassy image it is
/// the sole resident of `.ccmram`; the P3 slice replaces this byte-array
/// stand-in with the real `Graph` static under the same section name.
/// The type is all-zero (`Graph::zeroed()`), so the NOLOAD section only
/// needs the `__pre_init` zero loop, never a flash image.
#[unsafe(link_section = ".ccmram.graph")]
#[unsafe(no_mangle)]
pub static mut GRAPH: [u8; 8062] = [0; 8062];

/// 4 KiB SPI workspace. DMA-reachable, so it stays in main SRAM `.bss`;
/// `invariants.ld` rejects any other placement. Retained twin:
/// `rust/boards/retained.rs:104`.
#[unsafe(no_mangle)]
pub static mut spi_buffer: [u8; 4096] = [0; 4096];

/// 384 B I2S DMA double buffer (2 x 48 x u32). Retained twin:
/// `rust/backend/board_glue.c:18`.
#[unsafe(no_mangle)]
pub static mut audio_dma: [u32; 96] = [0; 96];
