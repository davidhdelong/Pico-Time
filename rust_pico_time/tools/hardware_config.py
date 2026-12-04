"""Validate Pico 2 W peripheral mux and emit Rust deployment settings."""

DEFAULTS = {
    'PICO_GPS_UART_ID': '0', 'PICO_GPS_UART_TX_PIN': '0', 'PICO_GPS_UART_RX_PIN': '1',
    'PICO_GPS_CONFIGURE_MODULE': '1', 'PICO_GPS_UART_BOOT_BAUD': '9600',
    'PICO_GPS_UART_BAUD': 'AUTO',
    'PICO_RTC_I2C_ID': '0', 'PICO_RTC_SDA_PIN': '4', 'PICO_RTC_SCL_PIN': '5',
    'PICO_RTC_I2C_BAUD': '100000',
}

# RP2350 UART and AUX mux options on the Pico 2 W header, matched to Embassy.
UART_TX = ({0, 2, 12, 14, 16, 18, 28}, {4, 6, 8, 10, 20, 22, 26})
UART_RX = ({1, 3, 13, 15, 17, 19}, {5, 7, 9, 11, 21, 27})
PCAS_BAUD = (4800, 9600, 19200, 38400, 57600, 115200)


def settings(env, number, ubx):
    uart = number('PICO_GPS_UART_ID', 1)
    tx = number('PICO_GPS_UART_TX_PIN', 28)
    rx = number('PICO_GPS_UART_RX_PIN', 28)
    if tx not in UART_TX[uart]:
        raise ValueError(f'PICO_GPS_UART_TX_PIN cannot route UART{uart} TX on GPIO{tx}')
    if rx not in UART_RX[uart]:
        raise ValueError(f'PICO_GPS_UART_RX_PIN cannot route UART{uart} RX on GPIO{rx}')
    configure = bool(number('PICO_GPS_CONFIGURE_MODULE', 1))
    boot = number('PICO_GPS_UART_BOOT_BAUD', 1_000_000, 1200)
    baud = (38400 if ubx else 115200) if env['PICO_GPS_UART_BAUD'] == 'AUTO' else (
        number('PICO_GPS_UART_BAUD', 1_000_000, 1200))
    baud_code = PCAS_BAUD.index(baud) if baud in PCAS_BAUD else None
    if not ubx and configure and boot != baud and baud_code is None:
        raise ValueError('PICO_GPS_UART_BAUD has no L76K PCAS baud command')
    change = configure and not ubx and boot != baud

    i2c = number('PICO_RTC_I2C_ID', 1)
    sda = number('PICO_RTC_SDA_PIN', 28)
    scl = number('PICO_RTC_SCL_PIN', 28)
    if sda % 4 != 2 * i2c or sda in (23, 24, 25):
        raise ValueError(f'PICO_RTC_SDA_PIN cannot route I2C{i2c} SDA on GPIO{sda}')
    if scl % 4 != 2 * i2c + 1 or scl in (23, 24, 25):
        raise ValueError(f'PICO_RTC_SCL_PIN cannot route I2C{i2c} SCL on GPIO{scl}')
    i2c_baud = number('PICO_RTC_I2C_BAUD', 400_000, 10_000)
    pins = [('GPS UART TX', tx), ('GPS UART RX', rx), ('RTC I2C SDA', sda), ('RTC I2C SCL', scl)]
    return pins, (
        f'type GpsUart = embassy_rp::peripherals::UART{uart};\n'
        f'macro_rules! gps_uart_interrupt {{ () => {{ embassy_rp::bind_interrupts!(struct GpsIrqs {{ UART{uart}_IRQ => gps_uart::RxInterrupt; }}); }}; }}\n'
        f'type RtcI2c = embassy_rp::peripherals::I2C{i2c};\n'
        f'const GPS_UART_INDEX: u8 = {uart};\n'
        f'const GPS_CONFIGURE_MODULE: bool = {str(configure).lower()};\n'
        f'const GPS_START_BAUD: u32 = {boot if change else baud};\n'
        f'const GPS_UART_BAUD: u32 = {baud};\n'
        f'const GPS_CHANGE_BAUD_COMMAND: Option<&str> = {f"""Some("PCAS01,{baud_code}")""" if change else "None"};\n'
        f'const RTC_I2C_BAUD: u32 = {i2c_baud};\n'
        f'macro_rules! gps_uart_pins {{ ($p:ident) => {{ ($p.UART{uart}, $p.PIN_{tx}, $p.PIN_{rx}) }}; }}\n'
        f'macro_rules! rtc_i2c_pins {{ ($p:ident) => {{ ($p.I2C{i2c}, $p.PIN_{scl}, $p.PIN_{sda}) }}; }}\n'
    )
