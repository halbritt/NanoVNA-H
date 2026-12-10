/* Embassy H4 linker invariants. Included at the end of link_f303.x.
 *
 * Lines marked [retained:N] port rust/backend/invariants.ld line N
 * unchanged in meaning. Lines marked [new] enforce Embassy-only layout
 * rules from EMBASSY-PORT-PLAN.md section 0 item on linker assertions
 * and M1. See README.md in this directory for the full diff, including
 * retained behaviour this file cannot reproduce.
 */

/* [retained:2] Application window ends where saved data begins. */
ASSERT(ORIGIN(flash0) + LENGTH(flash0) == ORIGIN(flash7), "application and saved-data windows disagree")
/* [retained:3] No loadable content crosses 0x08023800. */
ASSERT(LOADADDR(.data) + SIZEOF(.data) <= ORIGIN(flash7), "firmware overlaps saved data")
/* [retained:4] Statics stay below the DFU magic word at 0x20009FFC. */
ASSERT(__ram0_free__ <= ORIGIN(ram0) + LENGTH(ram0), "RAM overlaps the DFU reservation")
/* [retained:5-6] The 4 KiB SPI workspace is word-aligned DMA SRAM. */
ASSERT((spi_buffer & 3) == 0, "spi_buffer must be word aligned")
ASSERT(spi_buffer >= ORIGIN(ram0) && spi_buffer + 4096 <= ORIGIN(ram0) + LENGTH(ram0), "workspace must fit in DMA SRAM")
/* [retained:8] The 384 B audio DMA buffer is word-aligned main SRAM. */
ASSERT(audio_dma >= ORIGIN(ram0) && audio_dma + 384 <= ORIGIN(ram0) + LENGTH(ram0) && (audio_dma & 3) == 0, "audio DMA must be aligned in main SRAM")
/* [retained:9-11] SPI DMA staging bytes, when present, are main SRAM. */
ASSERT(DEFINED(vna_spi_discard) ? (vna_spi_discard >= ORIGIN(ram0) && vna_spi_discard + 1 <= ORIGIN(ram0) + LENGTH(ram0)) : 1, "SPI DMA sink outside main SRAM")
ASSERT(DEFINED(vna_spi_repeat_word) ? (vna_spi_repeat_word >= ORIGIN(ram0) && vna_spi_repeat_word + 2 <= ORIGIN(ram0) + LENGTH(ram0)) : 1, "SPI DMA fill outside main SRAM")
ASSERT(DEFINED(vna_spi_ccm_tail) ? (vna_spi_ccm_tail >= ORIGIN(ram0) && vna_spi_ccm_tail + 1 <= ORIGIN(ram0) + LENGTH(ram0)) : 1, "SPI DMA tail outside main SRAM")

/* [new, replaces retained:7] The retained wrapper defines
   __vna_runtime_selected only when libretained.a is on the link line
   (rust/backend/retained-lld:23-24). An Embassy image must never carry
   it: its presence means retained objects reached this link. */
ASSERT(DEFINED(__vna_runtime_selected) == 0, "retained runtime object in Embassy link")

/* [new] GRAPH, and only GRAPH, lives in CCM. Two asserts make this
   exact: the second wildcard in link_f303.x captures every other
   .ccmram* input between __ccmram_graph_end__ and __ccmram_end__, so
   equality rejects a second resident in any other CCM section; and
   the .ccmram.graph input must total exactly 8,062 B, so a rogue
   symbol placed in GRAPH's own section (which the first wildcard
   would otherwise absorb before __ccmram_graph_end__) also fails.
   The size equality also means a too-small GRAPH stub cannot link. */
ASSERT(__ccmram_end__ == __ccmram_graph_end__, ".ccmram must contain only GRAPH")
ASSERT(__ccmram_graph_raw_end__ - __ccmram_start__ == 8062, ".ccmram.graph must hold exactly GRAPH (8062 B)")
ASSERT(GRAPH == __ccmram_start__, "GRAPH must be first in .ccmram")
ASSERT(GRAPH >= ORIGIN(ram4) && GRAPH + 8062 <= ORIGIN(ram4) + LENGTH(ram4), "GRAPH must fit in CCM RAM")

/* [new] Single bottom-of-RAM stack bounds. The size itself is a P4
   output; only placement is asserted here. */
ASSERT(__stack_base__ == ORIGIN(ram0), ".stack must start at bottom of RAM")
ASSERT(__stack_end__ > __stack_base__, ".stack must not be empty")
ASSERT((__stack_end__ & 7) == 0, "initial MSP must be 8-byte aligned")

/* [new, partial] The `config` alias is created in Rust by an assembler
   .set at T13_APP + AppState::CONFIG_OFFSET (retained:
   rust/boards/nanovna-h/instrument.rs:127), exactly as in the retained
   build, whose linker also never checked the offset: the Rust static
   name is mangled, so no linker expression can name T13_APP. What the
   linker can check is that a defined alias lands in main SRAM. The
   offset equality stays a source-level property of the board crate. */
ASSERT(DEFINED(config) ? (config >= ORIGIN(ram0) && config + 116 <= ORIGIN(ram0) + LENGTH(ram0)) : 1, "config alias outside main SRAM")
