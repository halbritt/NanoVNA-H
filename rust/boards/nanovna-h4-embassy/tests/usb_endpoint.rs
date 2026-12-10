//! The one un-intercepted endpoint-level USB test (plan M2 exit,
//! `docs/rust-port/EMBASSY-PORT-PLAN.md:230`; FEASIBILITY.md
//! section 5.3). Every other USB check forges bytes at a seam:
//! P1 at the control pipe only, and the Unicorn transport check
//! at the SPSC ring ends. Here the bytes flow through the real
//! `embassy-usb` stack instead:
//!
//! - control path: canned GET_DESCRIPTOR and SET_CONFIGURATION
//!   setup packets are answered by `UsbDevice`'s own control
//!   machine, built with the M2 firmware construction
//!   (`usb::device_config`, `usb::BusHandler`, 72/12/64 B
//!   buffers, explicit endpoints 0x82/0x01/0x81);
//! - data path: a host OUT packet is read through
//!   `CdcAcmClass`'s `Receiver::read_packet` over the `Driver`
//!   trait endpoint, echoed by the test, and written back
//!   through `Sender::write_packet`, which lands on the dummy
//!   IN endpoint below the `Driver` trait.
//!
//! The dummy sits only where hardware would sit (below the
//! `Driver` trait, as in P1). Nothing is injected at the ring,
//! queue or class seam. Host-only, like `tests/p1_probe.rs`.
#![cfg(not(target_arch = "arm"))]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use embassy_usb::class::cdc_acm::{CdcAcmClass, State};
use embassy_usb::driver::{
    Bus, ControlPipe, Direction, Driver, Endpoint, EndpointAddress, EndpointAllocError,
    EndpointError, EndpointIn, EndpointInfo, EndpointOut, EndpointType, Event, Unsupported,
};
use embassy_usb::Builder;
use nanovna_h4_embassy::usb;

#[derive(Default)]
struct Shared {
    setups: VecDeque<[u8; 8]>,
    /// (setup byte 3, data-in bytes, rejected) per setup packet.
    answers: Vec<(u8, Vec<u8>, bool)>,
    accepted: usize,
    out_packets: VecDeque<Vec<u8>>,
    in_packets: Vec<Vec<u8>>,
    host_done: bool,
}

struct DummyEp {
    info: EndpointInfo,
    shared: Rc<RefCell<Shared>>,
}
impl Endpoint for DummyEp {
    fn info(&self) -> &EndpointInfo {
        &self.info
    }
    async fn wait_enabled(&mut self) {}
}
impl EndpointIn for DummyEp {
    async fn write(&mut self, buf: &[u8]) -> Result<(), EndpointError> {
        if u8::from(self.info.addr) == 0x81 {
            self.shared.borrow_mut().in_packets.push(buf.to_vec());
        }
        Ok(())
    }
}
impl EndpointOut for DummyEp {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, EndpointError> {
        let shared = self.shared.clone();
        std::future::poll_fn(move |cx| {
            let mut shared = shared.borrow_mut();
            match shared.out_packets.pop_front() {
                Some(packet) => {
                    let n = packet.len().min(buf.len());
                    buf[..n].copy_from_slice(&packet[..n]);
                    std::task::Poll::Ready(Ok(n))
                }
                None => {
                    cx.waker().wake_by_ref();
                    std::task::Poll::Pending
                }
            }
        })
        .await
    }
}

struct DummyBus {
    shared: Rc<RefCell<Shared>>,
}
impl Bus for DummyBus {
    async fn enable(&mut self) {}
    async fn disable(&mut self) {}
    async fn poll(&mut self) -> Event {
        std::future::poll_fn(|cx| {
            let shared = self.shared.borrow();
            if shared.host_done && shared.setups.is_empty() {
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
    async fn accept(&mut self) {
        self.shared.borrow_mut().accepted += 1;
    }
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
    fn ep(&self, info: EndpointInfo) -> DummyEp {
        DummyEp { info, shared: self.shared.clone() }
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
        Ok(self.ep(EndpointInfo { addr, ep_type, max_packet_size, interval_ms }))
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
        Ok(self.ep(EndpointInfo { addr, ep_type, max_packet_size, interval_ms }))
    }
    fn start(self, _mps: u16) -> (DummyBus, DummyControl) {
        (
            DummyBus { shared: self.shared.clone() },
            DummyControl { shared: self.shared },
        )
    }
}

fn get_descriptor(descriptor_type: u8, index: u8, length: u16) -> [u8; 8] {
    [0x80, 6, index, descriptor_type, 0, 0, length as u8, (length >> 8) as u8]
}

#[test]
fn endpoint_level_control_and_cdc_echo() {
    let generation_before = usb::usb_generation.load(Ordering::Relaxed);
    let shared = Rc::new(RefCell::new(Shared {
        setups: VecDeque::from([
            get_descriptor(2, 0, 67), // CONFIGURATION
            [0x00, 9, 1, 0, 0, 0, 0, 0], // SET_CONFIGURATION 1
        ]),
        out_packets: VecDeque::from([b"PING42".to_vec()]),
        ..Shared::default()
    }));

    let driver = DummyDriver { shared: shared.clone(), next_in: 1, next_out: 1 };
    let config_buf: &'static mut [u8] = Box::leak(vec![0u8; 72].into_boxed_slice());
    let bos_buf: &'static mut [u8] = Box::leak(vec![0u8; 12].into_boxed_slice());
    let msos_buf: &'static mut [u8] = Box::leak(vec![0u8; 0].into_boxed_slice());
    let control_buf: &'static mut [u8] = Box::leak(vec![0u8; 64].into_boxed_slice());
    let mut builder = Builder::new(
        driver,
        usb::device_config("400"),
        config_buf,
        bos_buf,
        msos_buf,
        control_buf,
    );
    let handler: &'static mut usb::BusHandler = Box::leak(Box::new(usb::BusHandler));
    builder.handler(handler);
    let state: &'static mut State = Box::leak(Box::new(State::new()));
    let class = CdcAcmClass::new_with_endpoints(
        &mut builder,
        state,
        64,
        Some(EndpointAddress::from(0x82u8)),
        Some(EndpointAddress::from(0x01u8)),
        Some(EndpointAddress::from(0x81u8)),
    );
    let mut device = builder.build();
    let (mut sender, mut receiver) = class.split();

    let app_shared = shared.clone();
    let app = async move {
        receiver.wait_connection().await;
        let mut packet = [0u8; 64];
        let len = receiver.read_packet(&mut packet).await.expect("OUT packet");
        sender.write_packet(&packet[..len]).await.expect("IN packet");
        app_shared.borrow_mut().host_done = true;
    };
    embassy_futures::block_on(embassy_futures::join::join(device.run_until_suspend(), app));

    let shared = shared.borrow();
    // Control path: configuration descriptor served whole, then
    // SET_CONFIGURATION accepted by the device machine.
    assert_eq!(shared.answers.len(), 2, "both setup packets must be handled");
    assert_eq!(shared.answers[0].1.len(), 67, "configuration descriptor bytes");
    assert!(!shared.answers[0].2 && !shared.answers[1].2, "no control request may stall");
    assert!(shared.accepted >= 1, "SET_CONFIGURATION must be accepted");
    // The board BusHandler ran on the configured (and suspend)
    // events, so the generation moved.
    assert!(
        usb::usb_generation.load(Ordering::Relaxed) > generation_before,
        "usb_generation must bump on bus events"
    );
    // Data path: exactly the OUT bytes come back on EP1 IN.
    assert_eq!(shared.in_packets, vec![b"PING42".to_vec()]);
    println!("USBEP echo-ok control=config+set_configuration data=OUT->read_packet->write_packet->IN");
}
