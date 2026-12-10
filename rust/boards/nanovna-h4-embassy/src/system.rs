//! System control (plan M1): unique ID, reset, idle/WFI delegation
//! and the F303 DFU quiesce-and-jump.
//!
//! `enter_dfu` transliterates the retained F303 path in
//! `rust/backend/board_glue.c:366-406` (itself over
//! `NANOVNA_STM32_F303/board.c` `boardDFUEnter`), extended with the
//! two Embassy-only timers the plan section 3.2 DFU row adds: TIM4
//! (stock time driver) and TIM7 (InterruptExecutor). The retained
//! `usbDisconnectBus`/`usbStop` pair has no object here until L5;
//! the USB peripheral is instead forced into reset + power-down via
//! CNTR, which is the quiesce available at this layer.
use vna_hal as hal;

fn rd(address: usize) -> u32 {
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn wr(address: usize, value: u32) {
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}

pub struct System;

/// STM32F303 factory unique ID, 96 bits at 0x1FFF_F7AC.
const UID: usize = 0x1FFF_F7AC;
/// System-memory (ROM bootloader) base (board.c
/// `STM32F303xC_SYSTEM_MEMORY`).
const ROM: usize = 0x1FFF_D800;

impl hal::SystemControl for System {
    fn unique_id(&self) -> [u32; 3] {
        [rd(UID), rd(UID + 4), rd(UID + 8)]
    }

    fn reset(&mut self) -> ! {
        cortex_m::peripheral::SCB::sys_reset()
    }

    #[inline(never)] // cold path; keeps a harness-callable symbol like retained vna_dfu
    fn enter_dfu(&mut self) -> ! {
        // USB: FRES + PDWN (CNTR at 0x4000_5C40 bits 0/1).
        wr(0x4000_5C40, 0b11);
        cortex_m::interrupt::disable();
        // DMA1 CH2/CH3/CH4 CCR (0x4002_0000; CH2 +0x1C, +0x14 each).
        wr(0x4002_001C, 0);
        wr(0x4002_0030, 0);
        wr(0x4002_0044, 0);
        // SPI2 I2SCFGR.I2SE (0x4000_3800 + 0x1C, bit 10), SPI1 CR1.SPE
        // (0x4001_3000, bit 6), I2C1 CR1.PE (0x4000_5400, bit 0).
        wr(0x4000_381C, rd(0x4000_381C) & !(1 << 10));
        wr(0x4001_3000, rd(0x4001_3000) & !(1 << 6));
        wr(0x4000_5400, rd(0x4000_5400) & !1);
        wr(0x4001_3800, 0); // USART1 CR1
        wr(0x5000_0004, 0); // ADC1 IER
        wr(0x5000_0104, 0); // ADC2 IER
        // TIM2/TIM3 (retained list) + TIM4/TIM7 (Embassy additions):
        // DIER cleared and CEN stopped for each.
        for base in [0x4000_0000usize, 0x4000_0400, 0x4000_0800, 0x4000_1400] {
            wr(base + 0x0C, 0);
            wr(base, rd(base) & !1);
        }
        wr(0x4001_0400, 0); // EXTI IMR
        wr(0xE000_E010, 0); // SysTick CTRL
        for i in 0..3 {
            wr(0xE000_E180 + 4 * i, 0xFFFF_FFFF); // NVIC ICER
            wr(0xE000_E280 + 4 * i, 0xFFFF_FFFF); // NVIC ICPR
        }
        wr(0xE000_ED04, (1 << 25) | (1 << 27)); // ICSR PENDSTCLR|PENDSVCLR
        wr(0xE000_ED08, ROM as u32); // SCB VTOR
        let stack = rd(ROM);
        let reset = rd(ROM + 4);
        cortex_m::asm::dsb();
        cortex_m::asm::isb();
        // No compiler epilogue may use the application stack after the
        // switch (board_glue.c:398-401, same instruction sequence).
        unsafe {
            core::arch::asm!(
                "msr control, {ctl}",
                "isb",
                "msr msp, {sp}",
                "cpsie i",
                "bx {pc}",
                ctl = in(reg) 0u32,
                sp = in(reg) stack,
                pc = in(reg) reset,
                options(noreturn),
            );
        }
    }

    fn idle(&mut self) {
        // Bounded yield: the same at-most-1 ms WFI wait, so a paused
        // instrument pass is re-served even with no interrupt source.
        crate::clock::wait_for_interrupt();
    }

    fn wait_for_interrupt(&mut self) {
        crate::clock::wait_for_interrupt();
    }
}
