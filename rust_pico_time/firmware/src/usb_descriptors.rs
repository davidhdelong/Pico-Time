//! The actual descriptor builder is shared with native USB contract tests.
use embassy_usb::{
    class::cdc_acm::{CdcAcmClass, State},
    driver::Driver,
    msos::{CompatibleIdFeatureDescriptor, PropertyData, RegistryPropertyFeatureDescriptor},
    Builder, Config, Handler, UsbDevice,
};
use pico_time_core::usb_policy;

pub trait Events {
    fn configured(&mut self, configured: bool);
    fn reset_requested(&mut self, action: usb_policy::Reset);
}
pub struct ResetHandler<E>(pub E);
impl<E: Events> Handler for ResetHandler<E> {
    fn enabled(&mut self, enabled: bool) {
        if !enabled {
            self.0.configured(false);
        }
    }
    fn configured(&mut self, configured: bool) {
        self.0.configured(configured);
    }
    fn reset(&mut self) {
        self.0.configured(false);
    }
    fn control_out(
        &mut self,
        req: embassy_usb::control::Request,
        data: &[u8],
    ) -> Option<embassy_usb::control::OutResponse> {
        use embassy_usb::{
            control::{OutResponse, Recipient, RequestType},
            driver::Direction,
        };
        let bm = if req.direction == Direction::In {
            0x80
        } else {
            0
        } | ((req.request_type as u8) << 5)
            | req.recipient as u8;
        if let Some(action) =
            usb_policy::decode(bm, req.request, req.value, req.index, req.length, data)
        {
            self.0.reset_requested(action);
            if req.request_type == RequestType::Vendor {
                return Some(OutResponse::Accepted);
            }
        }
        if req.request_type == RequestType::Vendor
            && req.recipient == Recipient::Interface
            && req.index == usb_policy::RESET_INTERFACE
        {
            return Some(OutResponse::Rejected);
        }
        None
    }
}

pub struct Buffers<'a> {
    pub config: [u8; 256],
    pub bos: [u8; 256],
    pub msos: [u8; 256],
    pub control: [u8; 64],
    pub cdc: State<'a>,
}
impl Buffers<'_> {
    pub const fn new() -> Self {
        Self {
            config: [0; 256],
            bos: [0; 256],
            msos: [0; 256],
            control: [0; 64],
            cdc: State::new(),
        }
    }
}
pub fn build<'a, D: Driver<'a>>(
    driver: D,
    serial: Option<&'a str>,
    buffers: &'a mut Buffers<'a>,
    handler: &'a mut dyn Handler,
) -> (UsbDevice<'a, D>, CdcAcmClass<'a, D>) {
    let mut config = Config::new(usb_policy::VID, usb_policy::PID);
    config.manufacturer = Some("Raspberry Pi");
    config.product = Some("Pico");
    config.serial_number = serial;
    config.device_release = 0x0100;
    config.max_power = 250;
    let mut builder = Builder::new(
        driver,
        config,
        &mut buffers.config,
        &mut buffers.bos,
        &mut buffers.msos,
        &mut buffers.control,
    );
    // Register before CDC so we can observe the SDK magic-baud request, then
    // return None and let CDC perform its normal line-coding update/ACK.
    builder.handler(handler);
    builder.msos_descriptor(0x0603_0000, 1);
    let cdc = CdcAcmClass::new(&mut builder, &mut buffers.cdc, 64);
    {
        let mut function = builder.function(0xff, 0, 1);
        function.msos_feature(CompatibleIdFeatureDescriptor::new("WINUSB", ""));
        function.msos_feature(RegistryPropertyFeatureDescriptor::new(
            "DeviceInterfaceGUID",
            PropertyData::Sz(usb_policy::RESET_GUID),
        ));
        let mut interface = function.interface();
        assert_eq!(
            u8::from(interface.interface_number()) as u16,
            usb_policy::RESET_INTERFACE
        );
        let _ = interface.alt_setting(0xff, 0, 1, None);
    }
    (builder.build(), cdc)
}
