// Shared with the host instruction simulator. Keep timing changes testable.
pub fn program() -> ::pio::Program<32> {
    ::pio::pio_asm!(
        "mov x, ~null",
        "loop:",
        "jmp pin, capture",
        "jmp x--, loop",
        "jmp loop",
        "capture:",
        "mov isr, x",
        "push block",
        "irq 1",
        "high:",
        "jmp pin, high_dec",
        "jmp loop",
        "high_dec:",
        "jmp x--, high",
        "jmp high"
    )
    .program
}
