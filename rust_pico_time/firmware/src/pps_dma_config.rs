//! Shared register plan, exercised on the host against RP2350 PAC field values.
#[cfg(target_arch = "arm")]
use embassy_rp::pac;
#[cfg(not(target_arch = "arm"))]
use rp_pac as pac;

pub fn control(channel: u8, dreq: pac::dma::vals::TreqSel) -> pac::dma::regs::CtrlTrig {
    let mut control = pac::dma::regs::CtrlTrig::default();
    control.set_treq_sel(dreq);
    control.set_data_size(pac::dma::vals::DataSize::SIZE_WORD);
    control.set_incr_read(false);
    control.set_incr_write(true);
    control.set_ring_sel(true);
    control.set_ring_size(6); // 16 words, 64-byte aligned address wrap.
    control.set_chain_to(channel);
    control.set_irq_quiet(true);
    control.set_en(true);
    control
}

pub fn count() -> pac::dma::regs::ChTransCount {
    let mut count = pac::dma::regs::ChTransCount::default();
    count.set_count(0x0fff_ffff); // Same encoded word as Pico SDK's endless helper.
    count.set_mode(pac::dma::vals::TransCountMode::ENDLESS);
    count
}
