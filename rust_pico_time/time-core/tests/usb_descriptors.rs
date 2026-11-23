//! Exercise the actual firmware descriptor builder/handler through USB requests.
#[allow(dead_code)]
#[path = "../../firmware/src/usb_descriptors.rs"]
mod descriptors;
use embassy_usb::driver::*;
use pico_time_core::usb_policy::Reset;
use std::{
    cell::RefCell,
    future::{pending, Future},
    pin::pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

#[derive(Clone)]
struct Request {
    setup: [u8; 8],
    payload: Vec<u8>,
}
fn request(bm: u8, code: u8, value: u16, index: u16, length: u16, payload: &[u8]) -> Request {
    let mut setup = [bm, code, 0, 0, 0, 0, 0, 0];
    setup[2..4].copy_from_slice(&value.to_le_bytes());
    setup[4..6].copy_from_slice(&index.to_le_bytes());
    setup[6..8].copy_from_slice(&length.to_le_bytes());
    Request {
        setup,
        payload: payload.to_vec(),
    }
}
#[derive(Default, Clone)]
struct Response {
    data: Vec<u8>,
    accepted: bool,
    rejected: bool,
}
struct Trace {
    requests: Vec<Request>,
    responses: Vec<Response>,
    next: usize,
}
type Shared = Rc<RefCell<Trace>>;
struct MockDriver {
    trace: Shared,
    next_in: usize,
    next_out: usize,
}
struct Ep(EndpointInfo);
impl Endpoint for Ep {
    fn info(&self) -> &EndpointInfo {
        &self.0
    }
    async fn wait_enabled(&mut self) {
        pending().await
    }
}
impl EndpointOut for Ep {
    async fn read(&mut self, _: &mut [u8]) -> Result<usize, EndpointError> {
        pending().await
    }
}
impl EndpointIn for Ep {
    async fn write(&mut self, _: &[u8]) -> Result<(), EndpointError> {
        pending().await
    }
}
struct MockBus {
    trace: Shared,
    phase: u8,
}
impl Bus for MockBus {
    async fn enable(&mut self) {}
    async fn disable(&mut self) {}
    async fn poll(&mut self) -> Event {
        if self.phase < 2 {
            self.phase += 1;
            return if self.phase == 1 {
                Event::PowerDetected
            } else {
                Event::Reset
            };
        }
        let done = {
            let trace = self.trace.borrow();
            trace.next == trace.requests.len()
        };
        if done {
            Event::Suspend
        } else {
            pending().await
        }
    }
    fn endpoint_set_enabled(&mut self, _: EndpointAddress, _: bool) {}
    fn endpoint_set_stalled(&mut self, _: EndpointAddress, _: bool) {}
    fn endpoint_is_stalled(&mut self, _: EndpointAddress) -> bool {
        false
    }
    async fn remote_wakeup(&mut self) -> Result<(), Unsupported> {
        Err(Unsupported)
    }
}
struct Pipe {
    trace: Shared,
    payload: Vec<u8>,
}
impl ControlPipe for Pipe {
    fn max_packet_size(&self) -> usize {
        64
    }
    async fn setup(&mut self) -> [u8; 8] {
        let request = {
            let mut t = self.trace.borrow_mut();
            if t.next == t.requests.len() {
                None
            } else {
                let request = t.requests[t.next].clone();
                t.next += 1;
                t.responses.push(Response::default());
                Some(request)
            }
        };
        match request {
            Some(request) => {
                self.payload = request.payload;
                request.setup
            }
            None => pending().await,
        }
    }
    async fn data_out(&mut self, buf: &mut [u8], _: bool, _: bool) -> Result<usize, EndpointError> {
        let n = buf.len().min(self.payload.len());
        buf[..n].copy_from_slice(&self.payload[..n]);
        self.payload.drain(..n);
        Ok(n)
    }
    async fn data_in(&mut self, data: &[u8], _: bool, last: bool) -> Result<(), EndpointError> {
        let mut trace = self.trace.borrow_mut();
        let response = trace.responses.last_mut().unwrap();
        response.data.extend_from_slice(data);
        response.accepted |= last;
        Ok(())
    }
    async fn accept(&mut self) {
        self.trace
            .borrow_mut()
            .responses
            .last_mut()
            .unwrap()
            .accepted = true;
    }
    async fn reject(&mut self) {
        self.trace
            .borrow_mut()
            .responses
            .last_mut()
            .unwrap()
            .rejected = true;
    }
    async fn accept_set_address(&mut self, _: u8) {
        self.accept().await;
    }
}
impl<'a> Driver<'a> for MockDriver {
    type EndpointIn = Ep;
    type EndpointOut = Ep;
    type Bus = MockBus;
    type ControlPipe = Pipe;
    fn alloc_endpoint_out(
        &mut self,
        ep_type: EndpointType,
        addr: Option<EndpointAddress>,
        max_packet_size: u16,
        interval_ms: u8,
    ) -> Result<Ep, EndpointAllocError> {
        let addr = addr.unwrap_or_else(|| {
            let a = EndpointAddress::from_parts(self.next_out, Direction::Out);
            self.next_out += 1;
            a
        });
        Ok(Ep(EndpointInfo {
            addr,
            ep_type,
            max_packet_size,
            interval_ms,
        }))
    }
    fn alloc_endpoint_in(
        &mut self,
        ep_type: EndpointType,
        addr: Option<EndpointAddress>,
        max_packet_size: u16,
        interval_ms: u8,
    ) -> Result<Ep, EndpointAllocError> {
        let addr = addr.unwrap_or_else(|| {
            let a = EndpointAddress::from_parts(self.next_in, Direction::In);
            self.next_in += 1;
            a
        });
        Ok(Ep(EndpointInfo {
            addr,
            ep_type,
            max_packet_size,
            interval_ms,
        }))
    }
    fn start(self, size: u16) -> (MockBus, Pipe) {
        assert_eq!(size, 64);
        (
            MockBus {
                trace: self.trace.clone(),
                phase: 0,
            },
            Pipe {
                trace: self.trace,
                payload: Vec::new(),
            },
        )
    }
}
#[derive(Default)]
struct Captured {
    configured: bool,
    resets: Vec<Reset>,
}
struct Capture(Rc<RefCell<Captured>>);
impl descriptors::Events for Capture {
    fn configured(&mut self, value: bool) {
        self.0.borrow_mut().configured = value;
    }
    fn reset_requested(&mut self, action: Reset) {
        self.0.borrow_mut().resets.push(action);
    }
}
fn run(requests: Vec<Request>) -> (Vec<Response>, Rc<RefCell<Captured>>, u32) {
    let trace = Rc::new(RefCell::new(Trace {
        requests,
        responses: Vec::new(),
        next: 0,
    }));
    let captured = Rc::new(RefCell::new(Captured::default()));
    let driver = MockDriver {
        trace: trace.clone(),
        next_in: 1,
        next_out: 1,
    };
    let mut buffers = descriptors::Buffers::new();
    let mut handler = descriptors::ResetHandler(Capture(captured.clone()));
    let (mut device, cdc) =
        descriptors::build(driver, Some("44E15817A454A436"), &mut buffers, &mut handler);
    let usage = device.buffer_usage();
    assert!(
        usage.config_descriptor_used <= 256
            && usage.bos_descriptor_used <= 256
            && usage.msos_descriptor_used <= 256
    );
    let mut cx = Context::from_waker(Waker::noop());
    assert!(matches!(
        pin!(device.run_until_suspend()).poll(&mut cx),
        Poll::Ready(())
    ));
    let rate = cdc.line_coding().data_rate();
    let responses = trace.borrow().responses.clone();
    (responses, captured, rate)
}
fn descriptor_records(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let n = data[at] as usize;
        assert!(n >= 2 && at + n <= data.len());
        out.push(&data[at..at + n]);
        at += n;
    }
    out
}

#[test]
fn actual_usb_device_exposes_sdk_identity_cdc_reset_and_windows_descriptors() {
    let requests = vec![
        request(0x80, 6, 0x100, 0, 18, &[]),
        request(0x80, 6, 0x200, 0, 256, &[]),
        request(0x80, 6, 0x303, 0x409, 64, &[]),
        request(0x80, 6, 0xf00, 0, 256, &[]),
        request(0xc0, 1, 0, 7, 256, &[]),
    ];
    let (response, captured, _) = run(requests);
    assert!(response.iter().all(|r| r.accepted && !r.rejected));
    let device = &response[0].data;
    assert_eq!(&device[8..12], &[0x8a, 0x2e, 9, 0]);
    assert_eq!(&device[4..7], &[0xef, 2, 1]);
    assert_eq!(&device[2..4], &[0x10, 2]);
    let config = &response[1].data;
    assert_eq!(
        u16::from_le_bytes(config[2..4].try_into().unwrap()) as usize,
        config.len()
    );
    assert_eq!((config[4], config[8]), (3, 125));
    let records = descriptor_records(config);
    let interfaces: Vec<_> = records
        .iter()
        .filter(|r| r[1] == 4)
        .map(|r| (r[2], r[4], r[5], r[6], r[7]))
        .collect();
    assert_eq!(
        interfaces,
        vec![(0, 1, 2, 2, 0), (1, 2, 0x0a, 0, 0), (2, 0, 0xff, 0, 1)]
    );
    let endpoints: Vec<_> = records
        .iter()
        .filter(|r| r[1] == 5)
        .map(|r| (r[3] & 3, u16::from_le_bytes([r[4], r[5]])))
        .collect();
    assert_eq!(endpoints, vec![(3, 8), (2, 64), (2, 64)]);
    let serial = String::from_utf16(
        &response[2].data[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect::<Vec<_>>(),
    )
    .unwrap();
    assert_eq!(serial, "44E15817A454A436");
    assert_eq!(response[3].data[1], 0x0f);
    let msos = &response[4].data;
    assert_eq!(
        u16::from_le_bytes(msos[8..10].try_into().unwrap()) as usize,
        msos.len()
    );
    assert!(msos.windows(8).any(|w| w == b"WINUSB\0\0"));
    let guid: Vec<_> = pico_time_core::usb_policy::RESET_GUID
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert!(msos.windows(guid.len()).any(|w| w == guid));
    assert!(msos.windows(8).any(|w| w[..6] == [8, 0, 2, 0, 2, 0])); // reset function subset, interface 2
    assert!(captured.borrow().resets.is_empty());
}

#[test]
fn actual_control_handler_forwards_cdc_and_rejects_wrong_reset_requests() {
    let requests = vec![
        request(0, 5, 1, 0, 0, &[]),
        request(0, 9, 1, 0, 0, &[]),
        request(0x21, 0x20, 0, 0, 7, &[0xb0, 4, 0, 0, 0, 0, 8]),
        request(0x21, 0x20, 0, 0, 7, &[0, 0xc2, 1, 0, 0, 0, 8]),
        request(0x21, 0x22, 1, 0, 0, &[]),
        request(0xa1, 0x21, 0, 0, 7, &[]),
        request(0x41, 2, 0, 2, 0, &[]),
        request(0x41, 3, 0, 2, 0, &[]),
        request(0x21, 0x20, 0, 1, 7, &[0xb0, 4, 0, 0, 0, 0, 8]),
    ];
    let (response, captured, rate) = run(requests);
    assert_eq!(rate, 115200);
    assert!(response[..7].iter().all(|r| r.accepted && !r.rejected));
    assert!(response[7..].iter().all(|r| r.rejected && !r.accepted));
    assert_eq!(&response[5].data[..4], &115200u32.to_le_bytes());
    let captured = captured.borrow();
    assert!(captured.configured);
    assert_eq!(
        captured.resets,
        vec![
            Reset::Bootsel {
                disable: 0,
                gpio: None,
                active_low: false
            },
            Reset::Flash
        ]
    );
}

#[test]
fn usb_detach_and_bus_reset_clear_the_configuration_diagnostic() {
    use embassy_usb::Handler;
    let captured = Rc::new(RefCell::new(Captured::default()));
    let mut handler = descriptors::ResetHandler(Capture(captured.clone()));
    handler.configured(true);
    assert!(captured.borrow().configured);
    handler.enabled(false);
    assert!(!captured.borrow().configured);
    handler.configured(true);
    handler.reset();
    assert!(!captured.borrow().configured);
    assert!(captured.borrow().resets.is_empty());
}
