# The original Makefile selects the board, ChibiOS port, CPU ABI and compiler flags.
# Only replace the application translation units. Make's dependency rules still apply.
# The original Makefile takes board sources relative to the working directory.
baseline := $(shell "$(RUST_BACKEND)/../checks/c-baseline")
ifneq ($(CURDIR),$(baseline))
$(error Run this makefile inside the verified C baseline)
endif
override CSRC = $(STARTUPSRC) $(KERNSRC) $(PORTSRC) $(OSALSRC) $(HALSRC) $(PLATFORMSRC) $(BOARDSRC) $(STREAMSSRC) $(baseline)/hardware.c $(baseline)/usbcfg.c $(RUST_BACKEND)/board_glue.c $(RUST_BACKEND)/spi_bus.c
override UINCDIR = .
ifeq ($(RETAINED_SIZE),1)
USE_OPT = -Os -fno-inline-small-functions -ggdb -fomit-frame-pointer -falign-functions=16 --specs=nano.specs -fstack-usage -std=c11
endif
include Makefile

.PHONY: retained-objects
retained-objects: $(OBJS)
	@rm -f "$(BUILDDIR)/libretained.next.a"
	$(AR) rcs "$(BUILDDIR)/libretained.next.a" $(OBJS)
	@mv "$(BUILDDIR)/libretained.next.a" "$(BUILDDIR)/libretained.a"
$(OBJDIR)/board_glue.o $(OBJDIR)/spi_bus.o: COPT += -Os
