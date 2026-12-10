//! P1 dummy-driver device-construction probe (plan M0 P1), landed as a
//! locked workspace test.  It recreates the L2 scratch probe recorded
//! in `rust/patches/embassy-usb/P1-PROBE.md`, but through the public
//! embassy-usb API only: the scratch reached private descriptor state
//! from inside the vendored crate, while this test drives the real
//! control pipe of a built `UsbDevice` with canned GET_DESCRIPTOR
//! setup packets and captures what the device sends back.
//!
//! The test prints the emitted bytes as `P1HEX <kind> <hex>` lines and
//! stall evidence as `P1STALL <kind>` lines.  `rust/run check-embassy`
//! feeds the hex into `rust/checks/usb_p1.py compare`, whose expected
//! bytes are anchored to the pinned C source, so the byte audit stays
//! independent of this file.  This test asserts only lengths, endpoint
//! allocations, buffer use and stall behaviour.
//!
//! Host-only: the dummy driver is `std`.  The thumb build never sees
//! this file (`cargo test` for the board package runs on the host).
#![cfg(not(target_arch = "arm"))]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use embassy_usb::class::cdc_acm::{CdcAcmClass, State};
use embassy_usb::driver::{
    Bus, ControlPipe, Direction, Driver, Endpoint, EndpointAddress, EndpointAllocError,
    EndpointError, EndpointIn, EndpointInfo, EndpointOut, EndpointType, Event, Unsupported,
};
use embassy_usb::{Builder, UsbVersion};
use nanovna_h4_embassy::usb;

#[derive(Default)]
struct Shared {
    setups: VecDeque<[u8; 8]>,
    allocs: Vec<(u8, u8, u16, u8)>,
    /// One entry per setup packet: (descriptor type, data-in bytes, rejected).
    answers: Vec<(u8, Vec<u8>, bool)>,
}

struct DummyEp {
    info: EndpointInfo,
}
impl Endpoint for DummyEp {
    fn info(&self) -> &EndpointInfo {
        &self.info
    }
    async fn wait_enabled(&mut self) {}
}
impl EndpointIn for DummyEp {
    async fn write(&mut self, _buf: &[u8]) -> Result<(), EndpointError> {
        Ok(())
    }
}
impl EndpointOut for DummyEp {
    async fn read(&mut self, _buf: &mut [u8]) -> Result<usize, EndpointError> {
        Ok(0)
    }
}

struct DummyBus {
    shared: Rc<RefCell<Shared>>,
}
impl Bus for DummyBus {
    async fn enable(&mut self) {}
    async fn disable(&mut self) {}
    async fn poll(&mut self) -> Event {
        // Pend while setup packets remain; suspend once the queue is
        // drained so `run_until_suspend` returns.  The self-wake makes
        // the host executor re-poll instead of parking forever.
        std::future::poll_fn(|cx| {
            if self.shared.borrow().setups.is_empty() {
                std::task::Poll::Ready(Event::Suspend)
            } else {
                cx.waker().wake_by_ref();
                std::task::Poll::Pending
            }
        })
        .await
    }
    fn endpoint_set_enabled(&mut self, _a: EndpointAddress, _e: bool) {}
    fn endpoint_set_stalled(&mut self, _a: EndpointAddress, _s: bool) {}
    fn endpoint_is_stalled(&mut self, _a: EndpointAddress) -> bool {
        false
    }
    async fn remote_wakeup(&mut self) -> Result<(), Unsupported> {
        Err(Unsupported)
    }
}

struct DummyControl {
    shared: Rc<RefCell<Shared>>,
}
impl ControlPipe for DummyControl {
    fn max_packet_size(&self) -> usize {
        64
    }
    async fn setup(&mut self) -> [u8; 8] {
        std::future::poll_fn(|cx| {
            let mut shared = self.shared.borrow_mut();
            match shared.setups.pop_front() {
                Some(setup) => {
                    shared.answers.push((setup[3], Vec::new(), false));
                    std::task::Poll::Ready(setup)
                }
                None => {
                    cx.waker().wake_by_ref();
                    std::task::Poll::Pending
                }
            }
        })
        .await
    }
    async fn data_out(&mut self, _b: &mut [u8], _f: bool, _l: bool) -> Result<usize, EndpointError> {
        Ok(0)
    }
    async fn data_in(&mut self, data: &[u8], _f: bool, _l: bool) -> Result<(), EndpointError> {
        if let Some(answer) = self.shared.borrow_mut().answers.last_mut() {
            answer.1.extend_from_slice(data);
        }
        Ok(())
    }
    async fn accept(&mut self) {}
    async fn reject(&mut self) {
        if let Some(answer) = self.shared.borrow_mut().answers.last_mut() {
            answer.2 = true;
        }
    }
    async fn accept_set_address(&mut self, _a: u8) {}
}

struct DummyDriver {
    shared: Rc<RefCell<Shared>>,
    next_in: u8,
    next_out: u8,
}
impl DummyDriver {
    fn record(&self, info: EndpointInfo) -> DummyEp {
        self.shared.borrow_mut().allocs.push((
            info.ep_type as u8,
            info.addr.into(),
            info.max_packet_size,
            info.interval_ms,
        ));
        DummyEp { info }
    }
}
impl<'a> Driver<'a> for DummyDriver {
    type EndpointOut = DummyEp;
    type EndpointIn = DummyEp;
    type ControlPipe = DummyControl;
    type Bus = DummyBus;

    fn alloc_endpoint_out(
        &mut self,
        ep_type: EndpointType,
        ep_addr: Option<EndpointAddress>,
        max_packet_size: u16,
        interval_ms: u8,
    ) -> Result<DummyEp, EndpointAllocError> {
        let addr = ep_addr.unwrap_or_else(|| {
            let a = EndpointAddress::from_parts(self.next_out as usize, Direction::Out);
            self.next_out += 1;
            a
        });
        Ok(self.record(EndpointInfo { addr, ep_type, max_packet_size, interval_ms }))
    }
    fn alloc_endpoint_in(
        &mut self,
        ep_type: EndpointType,
        ep_addr: Option<EndpointAddress>,
        max_packet_size: u16,
        interval_ms: u8,
    ) -> Result<DummyEp, EndpointAllocError> {
        let addr = ep_addr.unwrap_or_else(|| {
            let a = EndpointAddress::from_parts(self.next_in as usize, Direction::In);
            self.next_in += 1;
            a
        });
        Ok(self.record(EndpointInfo { addr, ep_type, max_packet_size, interval_ms }))
    }
    fn start(self, _mps: u16) -> (DummyBus, DummyControl) {
        (
            DummyBus { shared: self.shared.clone() },
            DummyControl { shared: self.shared },
        )
    }
}

fn get_descriptor(descriptor_type: u8, index: u8, length: u16) -> [u8; 8] {
    [
        0x80,
        6,
        index,
        descriptor_type,
        0,
        0,
        length as u8,
        (length >> 8) as u8,
    ]
}

fn run_probe(serial: &'static str, bcd: UsbVersion, setups: Vec<[u8; 8]>) -> Rc<RefCell<Shared>> {
    let shared = Rc::new(RefCell::new(Shared {
        setups: setups.into(),
        ..Shared::default()
    }));
    // Build through the M2 firmware construction (src/usb.rs
    // `device_config`) so the probe audits what main builds, then
    // vary only bcdUSB for the gate-threshold runs.
    let mut config = usb::device_config(serial);
    config.bcd_usb = bcd;

    let driver = DummyDriver { shared: shared.clone(), next_in: 1, next_out: 1 };
    let config_buf: &'static mut [u8] = Box::leak(vec![0u8; 72].into_boxed_slice());
    let bos_buf: &'static mut [u8] = Box::leak(vec![0u8; 12].into_boxed_slice());
    let msos_buf: &'static mut [u8] = Box::leak(vec![0u8; 0].into_boxed_slice());
    let control_buf: &'static mut [u8] = Box::leak(vec![0u8; 64].into_boxed_slice());
    let mut builder = Builder::new(driver, config, config_buf, bos_buf, msos_buf, control_buf);
    let state: &'static mut State = Box::leak(Box::new(State::new()));
    let _class = CdcAcmClass::new_with_endpoints(
        &mut builder,
        state,
        64,
        Some(EndpointAddress::from(0x82u8)),
        Some(EndpointAddress::from(0x01u8)),
        Some(EndpointAddress::from(0x81u8)),
    );
    let mut device = builder.build();
    let usage = device.buffer_usage();
    println!("P1USAGE config={} bos={} control={}", usage.config_descriptor_used, usage.bos_descriptor_used, usage.control_buffer_size);
    // M2 builder buffers are 72/12/64 B (plan M2); the built device
    // must fit inside them.
    assert!(usage.config_descriptor_used <= 72, "config descriptor exceeds its 72 B buffer");
    assert!(usage.bos_descriptor_used <= 12, "BOS exceeds its 12 B buffer");
    assert_eq!(usage.control_buffer_size, 64, "control buffer is not the 64 B M2 buffer");
    embassy_futures::block_on(device.run_until_suspend());
    shared
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn p1_descriptors_and_stalls_at_usb_1_1() {
    let shared = run_probe(
        "400",
        UsbVersion::OneOne,
        vec![
            get_descriptor(1, 0, 18),  // DEVICE
            get_descriptor(2, 0, 67),  // CONFIGURATION
            get_descriptor(3, 3, 64),  // STRING 3 (serial fallback)
            get_descriptor(15, 0, 12), // BOS
            get_descriptor(6, 0, 10),  // DEVICE_QUALIFIER
        ],
    );
    let shared = shared.borrow();
    // EndpointType: Control=0, Isochronous=1, Bulk=2, Interrupt=3.
    assert_eq!(shared.allocs, vec![(3, 0x82, 8, 255), (2, 0x01, 64, 0), (2, 0x81, 64, 0)]);
    let (device, config, serial, bos, qualifier) = (
        &shared.answers[0],
        &shared.answers[1],
        &shared.answers[2],
        &shared.answers[3],
        &shared.answers[4],
    );
    assert_eq!(device.1.len(), 18, "device descriptor length");
    assert!(!device.2, "device descriptor must be accepted");
    println!("P1HEX device {}", hex(&device.1));
    assert_eq!(config.1.len(), 67, "configuration descriptor length");
    assert!(!config.2, "configuration descriptor must be accepted");
    println!("P1HEX config {}", hex(&config.1));
    assert_eq!(serial.1.len(), 8, "fallback serial string length");
    assert!(!serial.2, "serial string must be accepted");
    println!("P1HEX string3-serial-fallback {}", hex(&serial.1));
    assert!(bos.2 && bos.1.is_empty(), "BOS must stall at bcdUSB 0x0110");
    println!("P1STALL bos");
    assert!(qualifier.2 && qualifier.1.is_empty(), "DEVICE_QUALIFIER must stall at bcdUSB 0x0110");
    println!("P1STALL qualifier");
}

#[test]
fn m2_uid_serial_algorithm_matches_usb_p1_vectors() {
    // Vectors from rust/checks/usb_p1.py:379-383, transcribed from
    // pinned usbcfg.c:215-232.
    let mut out = [0u8; 12];
    usb::uid_serial([0, 0, 0], &mut out);
    assert_eq!(&out, b"000000000000");
    usb::uid_serial([1, 2, 3], &mut out);
    assert_eq!(&out, b"2T0FBD7FGT3S");
    usb::uid_serial([0x1234_5678, 0x9ABC_DEF0, 0x0BAD_F00D], &mut out);
    assert_eq!(&out, b"D4OCAO7C8CMA");
    usb::uid_serial([u32::MAX; 3], &mut out);
    assert_eq!(&out, b"GKGG3FQIC0NE");
    // Boot-time selection: fallback without the mode bit. The UID
    // branch writes a shared boot buffer, so copy it out at once.
    assert_eq!(usb::select_serial(false, [1, 2, 3]), "400");
    let chosen = usb::select_serial(true, [0x1234_5678, 0x9ABC_DEF0, 0x0BAD_F00D]).to_owned();
    assert_eq!(chosen, "D4OCAO7C8CMA");
}

#[test]
fn p1_gate_thresholds_and_uid_serial_mode() {
    // USB 2.0: BOS still stalls (below 0x0201), qualifier is accepted.
    let shared = run_probe(
        "D4OCAO7C8CMA",
        UsbVersion::Two,
        vec![get_descriptor(15, 0, 12), get_descriptor(6, 0, 10)],
    );
    {
        let shared = shared.borrow();
        assert!(shared.answers[0].2, "BOS must stall at bcdUSB 0x0200");
        assert!(!shared.answers[1].2, "DEVICE_QUALIFIER must be accepted at bcdUSB 0x0200");
    }
    println!("P1ACCEPT qualifier-0200");
    // USB 2.1: BOS passes the gate.
    let shared = run_probe("D4OCAO7C8CMA", UsbVersion::TwoOne, vec![get_descriptor(15, 0, 12)]);
    let shared = shared.borrow();
    assert!(!shared.answers[0].2, "BOS must be accepted at bcdUSB 0x0210");
    println!("P1ACCEPT bos-0210");
}

