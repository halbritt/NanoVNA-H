
ASSERT(ORIGIN(flash0) + LENGTH(flash0) == ORIGIN(flash7), "application and saved-data windows disagree")
ASSERT(LOADADDR(.data) + SIZEOF(.data) <= ORIGIN(flash7), "firmware overlaps saved data")
ASSERT(__ram0_free__ <= ORIGIN(ram0) + LENGTH(ram0), "RAM overlaps the DFU reservation")
ASSERT((spi_buffer & 3) == 0, "spi_buffer must be word aligned")
ASSERT(spi_buffer >= ORIGIN(ram0) && spi_buffer + 4096 <= ORIGIN(ram0) + LENGTH(ram0), "workspace must fit in DMA SRAM")
ASSERT(DEFINED(__vna_runtime_selected), "use the linker in rust/.cargo/config.toml")
