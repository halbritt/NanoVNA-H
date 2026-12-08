# The original Makefile selects the board, ChibiOS port, CPU ABI and compiler flags.
# Only replace the application translation units. Make's dependency rules still apply.
override CSRC = $(STARTUPSRC) $(KERNSRC) $(PORTSRC) $(OSALSRC) $(HALSRC) $(PLATFORMSRC) $(BOARDSRC) $(STREAMSSRC) FatFs/ff.c FatFs/ffunicode.c hardware.c usbcfg.c rust/backend/board_glue.c rust/backend/spi_bus.c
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
