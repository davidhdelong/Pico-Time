#!/usr/bin/env python3
"""Private configuration import regression tests; use synthetic values only."""
import gzip
import os
from itertools import product
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import build
import presentation_config
import runtime_config
import verify_memory
import verify_gpio_irq
import export_dashboard
import health_schema
import subprocess
import sys


class RuntimeConfigurationTests(unittest.TestCase):
    def test_defaults_match_actual_c_definitions(self):
        source=(build.ROOT/'main.c').read_text()+'\n'+(build.ROOT/'rtc_holdover.h').read_text()
        defines=[]
        for key in runtime_config.DEFAULTS:
            name=key.removeprefix('PICO_')
            defines.append(next(line for line in source.splitlines() if line.startswith(f'#define {name} ')))
        program='#include <stdio.h>\n'+'\n'.join(defines)+'\nint main(void) {\n'
        for key in runtime_config.DEFAULTS:
            program+=f'printf("{key}=%.17g\\n",(double){key.removeprefix("PICO_")});\n'
        program+='return 0; }\n'
        with tempfile.TemporaryDirectory() as directory:
            executable=Path(directory)/'defaults'
            subprocess.run(['cc','-std=c11','-Wall','-Wextra','-Werror','-x','c','-',
                            '-o',str(executable)],input=program,text=True,check=True)
            actual=dict(line.split('=',1) for line in subprocess.check_output([str(executable)],text=True).splitlines())
        for key,value in runtime_config.DEFAULTS.items():
            self.assertEqual(float(value),float(actual[key]),key)

    def test_service_overrides_and_integer_bounds(self):
        output=runtime_config.settings({'PICO_HTTP_SERVER_ENABLE':'0','PICO_HTTP_SERVER_PORT':'65535',
            'PICO_TM1637_ENABLE':'0','PICO_SNTP_MAX_REQUESTS_PER_SECOND':'0'})
        for fragment in ['TM1637_ENABLE: bool = false','HTTP_SERVER_ENABLE: bool = false',
                         'HTTP_SERVER_PORT: u16 = 65535','SNTP_MAX_REQUESTS_PER_SECOND: u32 = 0']:
            self.assertIn(fragment,output)
        for key,values in {
            'PICO_HTTP_SERVER_ENABLE':['2','true','-1'], 'PICO_TM1637_ENABLE':['2','yes'],
            'PICO_HTTP_SERVER_PORT':['0','65536'],
            'PICO_SNTP_MAX_REQUESTS_PER_SECOND':['-1','4294967296'],
            'PICO_RTC_AGING_ENABLE':['2'], 'PICO_RTC_AGING_INVERT':['2'],
            'PICO_RTC_AGING_WINDOW_SEC':['-1','4294967296'],
            'PICO_RTC_AGING_MIN_SAMPLES':['-1','193','4294967296'],
            'PICO_RTC_AGING_MAX_STEP':['256','1; panic!()'],
        }.items():
            for value in values:
                with self.subTest(key=key,value=value),self.assertRaises(ValueError):runtime_config.settings({key:value})

    def test_gain_and_uncertainty_are_finite_and_emitted_as_numbers(self):
        output=runtime_config.settings({'PICO_RTC_AGING_ENABLE':'0','PICO_RTC_AGING_INVERT':'1',
            'PICO_RTC_AGING_WINDOW_SEC':'600','PICO_RTC_AGING_MIN_SAMPLES':'8',
            'PICO_RTC_AGING_MAX_STEP':'1','PICO_RTC_AGING_PPM_PER_LSB':'2.5e-1',
            'PICO_RTC_AGING_MAX_UNCERTAINTY_PPM':'0.01'})
        for fragment in ['enabled: false, invert: true','window_seconds: 600, min_samples: 8, max_step: 1',
                         'ppm_per_lsb: 0.25, max_uncertainty_ppm: 0.01']:
            self.assertIn(fragment,output)
        for key,values in {
            'PICO_RTC_AGING_PPM_PER_LSB':['0','-0.1','nan','inf','1; panic!()'],
            'PICO_RTC_AGING_MAX_UNCERTAINTY_PPM':['-1','nan','Infinity','1e999'],
        }.items():
            for value in values:
                with self.subTest(key=key,value=value),self.assertRaises(ValueError):runtime_config.settings({key:value})

    def test_custom_profile_compiles_with_actual_aging_type(self):
        values={'PICO_HTTP_SERVER_ENABLE':'0','PICO_HTTP_SERVER_PORT':'8080','PICO_TM1637_ENABLE':'0',
            'PICO_SNTP_MAX_REQUESTS_PER_SECOND':'4294967295','PICO_RTC_AGING_ENABLE':'0',
            'PICO_RTC_AGING_INVERT':'1','PICO_RTC_AGING_WINDOW_SEC':'4294967295',
            'PICO_RTC_AGING_MIN_SAMPLES':'192','PICO_RTC_AGING_MAX_STEP':'255',
            'PICO_RTC_AGING_PPM_PER_LSB':'0.25','PICO_RTC_AGING_MAX_UNCERTAINTY_PPM':'0.01'}
        program='extern crate self as pico_time_core;\n'
        program+=f'#[path="{build.WORK}/time-core/src/aging.rs"] pub mod aging;\n'
        program+=runtime_config.settings(values)+'''\nfn main() {
            assert!(!TM1637_ENABLE && !HTTP_SERVER_ENABLE);
            assert_eq!(HTTP_SERVER_PORT,8080); assert_eq!(SNTP_MAX_REQUESTS_PER_SECOND,u32::MAX);
            assert!(!AGING_CONFIG.enabled && AGING_CONFIG.invert && AGING_CONFIG.valid());
            assert_eq!(AGING_CONFIG.window_ns(),4_294_967_295_000_000_000);
            assert_eq!(AGING_CONFIG.min_samples,192); assert_eq!(AGING_CONFIG.max_step,255);
            assert_eq!(AGING_CONFIG.ppm_per_lsb,0.25); assert_eq!(AGING_CONFIG.max_uncertainty_ppm,0.01);
        }\n'''
        with tempfile.TemporaryDirectory() as directory:
            source=Path(directory)/'profile.rs';source.write_text(program)
            executable=Path(directory)/'profile'
            subprocess.run(['rustc','--edition=2021','-D','warnings',str(source),'-o',str(executable)],
                           cwd=build.WORK,env=build.environment(),check=True)
            subprocess.run([str(executable)],check=True)


class HealthSchemaTests(unittest.TestCase):
    def test_c_keys_and_types_are_extracted_for_both_receivers(self):
        source=(build.ROOT/'main.c').read_text()
        for ubx in [False,True]:
            fields=health_schema.required(source,ubx)
            self.assertGreater(len(fields),120)
            for name,kind in [('version','string'),('rtc_trust','string'),
                ('synced','boolean'),('rtc_32k_valid','boolean'),('fixq','number'),
                ('ntp_root_dispersion_ntp16_16','number')]:
                self.assertEqual(fields[name],kind)
            self.assertEqual('ubx_sat_total' in fields,ubx)
        fields={'a':'number','b':'boolean','c':'string'}
        health_schema.validate({'a':1,'b':True,'c':'ok'},fields)
        for bad in [{'a':True,'b':True,'c':'ok'},{'a':1,'b':1,'c':'ok'},{}]:
            with self.assertRaises(ValueError):health_schema.validate(bad,fields)


class GpioVectorTests(unittest.TestCase):
    def test_wrapper_is_the_vector_and_forwards_to_existing_hal(self):
        symbols = {'__INTERRUPTS': 0x10000040, '__wrap_IO_IRQ_BANK0': 0x10001000,
                   'IO_IRQ_BANK0': 0x10002000}
        assembly = '10001100: f001 f000 bl 10002000 <IO_IRQ_BANK0>'
        verify_gpio_irq.validate(symbols, 0x10001001, assembly)
        for vector in [0x10002001, 0x10001000]:
            with self.assertRaises(ValueError):
                verify_gpio_irq.validate(symbols, vector, assembly)
        with self.assertRaises(ValueError):
            verify_gpio_irq.validate(symbols, 0x10001001, '')
        with self.assertRaises(ValueError):
            verify_gpio_irq.validate({}, 0x10001001, assembly)


class DashboardExportTests(unittest.TestCase):
    def test_both_variants_match_the_actual_compiled_c_literal(self):
        source=(build.ROOT/'main.c').read_text()
        for ubx, wwvb in product((False, True), repeat=2):
            with self.subTest(ubx=ubx, wwvb=wwvb),tempfile.TemporaryDirectory() as tmp:
                program='#include <stdio.h>\n'+export_dashboard.declaration(source)+'\nint main(void) { return fwrite(http_dashboard,1,sizeof(http_dashboard)-1,stdout)!=sizeof(http_dashboard)-1; }\n'
                executable=Path(tmp)/'dashboard'
                subprocess.run(['cc','-std=c11','-Wall','-Wextra','-Werror',
                                f'-DGPS_PROTOCOL_UBX={int(ubx)}',f'-DWWVB_ENABLE={int(wwvb)}',
                                '-x','c','-','-o',str(executable)],
                               input=program,text=True,check=True)
                expected=subprocess.check_output([str(executable)])
                actual=export_dashboard.render(source,ubx,wwvb)
                self.assertEqual(actual.encode(),expected)
                self.assertEqual('UBX Satellites' in actual,ubx)
                self.assertEqual('WWVB radio-clock output' in actual,wwvb)
                self.assertEqual('/api/wwvb/' in actual,wwvb)
                self.assertNotIn('<script src=',actual)
                html = Path(tmp) / 'dashboard.html'
                subprocess.run([sys.executable, export_dashboard.__file__, str(build.ROOT / 'main.c'),
                                'ubx' if ubx else 'l76k', str(html), *(['--wwvb'] if wwvb else [])],
                               check=True)
                compressed = html.with_suffix('.html.gz').read_bytes()
                self.assertEqual(html.read_bytes(), expected)
                self.assertEqual(gzip.decompress(compressed), expected)
                self.assertLessEqual(len(compressed) + 256, 6144)


class MemoryLayoutTests(unittest.TestCase):
    def good(self):
        return dict(zip(verify_memory.REQUIRED,
                        [0x2002d074,0x2002d074,0x2002d078,0x2002d078,0x20080000]))

    def test_valid_ram_layout(self):
        verify_memory.validate(self.good())

    def test_observed_flash_stack_limit_is_rejected(self):
        symbols=self.good()
        symbols['__sheap']=symbols['_stack_end']=0x10114a60
        with self.assertRaises(ValueError):
            verify_memory.validate(symbols)

    def test_bad_order_alignment_missing_symbols_and_out_of_ram_top_fail(self):
        for changes in [{'__euninit':0x2002d080},{'_stack_end':0x2002d07c,'__sheap':0x2002d07c},
                        {'_stack_start':0x20080008},{'__sheap':0x2002d080}]:
            symbols=self.good();symbols.update(changes)
            with self.subTest(changes=changes),self.assertRaises(ValueError):
                verify_memory.validate(symbols)
        symbols=self.good();del symbols['_stack_end']
        with self.assertRaises(ValueError):verify_memory.validate(symbols)


class PresentationConfigurationTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.source = (build.ROOT / 'generated/timezone_data.c').read_text()

    def render(self, **values):
        return presentation_config.settings(values, self.source)

    def test_defaults(self):
        text = self.render()
        for expected in ['Mode::Auto', 'movement_km: 15', 'confirmations: 3',
                         'DISPLAY_LOCAL: bool = true', 'TM1637_BRIGHTNESS: u8 = 7']:
            self.assertIn(expected, text)

    def test_alternate_bus_mux_and_gps_startup(self):
        options = dict(PICO_GPS_UART_ID='1', PICO_GPS_UART_TX_PIN='8',
                       PICO_GPS_UART_RX_PIN='9', PICO_RTC_I2C_ID='1',
                       PICO_RTC_SDA_PIN='6', PICO_RTC_SCL_PIN='7',
                       PICO_RTC_I2C_BAUD='400000', PICO_GPS_UART_BAUD='38400')
        text = self.render(**options)
        for expected in ['$p.UART1, $p.PIN_8, $p.PIN_9', '$p.I2C1, $p.PIN_7, $p.PIN_6',
                         'RTC_I2C_BAUD: u32 = 400000', 'Some("PCAS01,3")']:
            self.assertIn(expected, text)
        direct = self.render(**options, PICO_GPS_CONFIGURE_MODULE='0')
        self.assertIn('GPS_START_BAUD: u32 = 38400', direct)
        self.assertIn('GPS_CHANGE_BAUD_COMMAND: Option<&str> = None', direct)
        ubx = self.render(CARGO_FEATURE_UBX='1')
        self.assertIn('GPS_START_BAUD: u32 = 38400', ubx)
        self.assertIn('GPS_CHANGE_BAUD_COMMAND: Option<&str> = None', ubx)
        for overrides in [dict(PICO_GPS_UART_RX_PIN='13'),
                          dict(PICO_RTC_SDA_PIN='10', PICO_GPS_PPS_PIN='10'),
                          dict(PICO_RTC_SCL_PIN='23'),
                          dict(PICO_GPS_UART_BAUD='230400')]:
            with self.subTest(overrides=overrides), self.assertRaises(ValueError):
                self.render(**(options | overrides))

    def test_invalid_deployment_controls_fail(self):
        for values in [dict(PICO_WIFI_AUTH='WPA4'),
                       dict(PICO_WIFI_RETRY_MIN_MS='3000', PICO_WIFI_RETRY_MAX_MS='2000'),
                       dict(PICO_PPS_AB_ALPHA_SHIFT='16'),
                       dict(PICO_RTC_HOLDOVER_MAX_ERROR_NS='1000000'),
                       dict(PICO_RTC_SYNC_INTERVAL_MS='5000', PICO_RTC_SYNC_EXTENDED_MS='1000')]:
            with self.subTest(values=values), self.assertRaises(ValueError):
                self.render(**values)

    def test_manual_embedded_zone_and_display_override(self):
        text = self.render(PICO_TIMEZONE_MODE='MANUAL',
                           PICO_TIMEZONE_MANUAL_NAME='America/Chicago',
                           PICO_DISPLAY_TIME_MODE='UTC', PICO_TM1637_BRIGHTNESS='0')
        self.assertIn('Mode::Manual(47)', text)
        self.assertIn('DISPLAY_LOCAL: bool = false', text)
        self.assertIn('TM1637_BRIGHTNESS: u8 = 0', text)

    def test_utc_mode(self):
        self.assertIn('Mode::Utc', self.render(PICO_TIMEZONE_MODE='UTC'))

    def test_invalid_modes_and_zone_fail(self):
        for key, value in [('PICO_TIMEZONE_MODE', 'manual'),
                           ('PICO_DISPLAY_TIME_MODE', 'AUTO'),
                           ('PICO_TIMEZONE_MANUAL_NAME', 'Not/AZone')]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.render(**{key: value})

    def test_numeric_ranges_and_injection_fail(self):
        for key, values in [('PICO_TM1637_BRIGHTNESS', ['8', '-1', '1; panic!()']),
                            ('PICO_TIMEZONE_MOVE_THRESHOLD_KM', ['20001', '-1', '1.5']),
                            ('PICO_TIMEZONE_CANDIDATE_COUNT', ['0', '256', ''])]:
            for value in values:
                with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                    self.render(**{key: value})

    def test_numeric_extremes(self):
        self.assertIn('movement_km: 0', self.render(PICO_TIMEZONE_MOVE_THRESHOLD_KM='0'))
        self.assertIn('movement_km: 20000', self.render(PICO_TIMEZONE_MOVE_THRESHOLD_KM='20000'))
        self.assertIn('confirmations: 255', self.render(PICO_TIMEZONE_CANDIDATE_COUNT='255'))

    def test_only_configuration_affects_output(self):
        self.assertEqual(self.render(), self.render(PICO_WIFI_PASSWORD='synthetic-secret'))
        public = presentation_config.configuration({'PICO_WIFI_PASSWORD': 'synthetic-secret'})
        self.assertNotIn('PICO_WIFI_PASSWORD', public)
        self.assertNotIn('synthetic-secret', str(public))

    def test_usb_debug_stays_disabled_unless_explicitly_configured(self):
        self.assertIn('DEBUG_LOG: bool = false', self.render())
        self.assertIn('DEBUG_LOG: bool = true', self.render(PICO_DEBUG_LOG='1'))
        for value in ['2','true','-1','1; panic!()']:
            with self.assertRaises(ValueError):self.render(PICO_DEBUG_LOG=value)

    def test_broadcast_defaults_and_overrides(self):
        text = self.render()
        self.assertIn('HEALTH_BROADCAST_ENABLE: bool = false', text)
        self.assertIn('HEALTH_BROADCAST_PORT: u16 = 4040', text)
        self.assertIn('HEALTH_BROADCAST_CRC: bool = false', text)
        text = self.render(PICO_HEALTH_BROADCAST_ENABLE='1',PICO_HEALTH_BROADCAST_PORT='65535',PICO_HEALTH_BROADCAST_CRC='1')
        self.assertIn('HEALTH_BROADCAST_ENABLE: bool = true', text)
        self.assertIn('HEALTH_BROADCAST_PORT: u16 = 65535', text)
        self.assertIn('HEALTH_BROADCAST_CRC: bool = true', text)

    def test_rssi_is_enabled_and_can_be_disabled_for_network_isolation(self):
        self.assertIn('WIFI_RSSI_ENABLE: bool = true', self.render())
        self.assertIn('WIFI_RSSI_ENABLE: bool = false', self.render(PICO_WIFI_RSSI_ENABLE='0'))
        with self.assertRaises(ValueError):
            self.render(PICO_WIFI_RSSI_ENABLE='2')

    def test_wwvb_pin_pair_and_dashboard_conflicts(self):
        self.assertIn('($p.PWM_SLICE2, $p.PIN_20, $p.PIN_21)', self.render())
        self.assertIn('($p.PWM_SLICE7, $p.PIN_14, $p.PIN_15)', self.render(
            CARGO_FEATURE_WWVB='1', PICO_WWVB_GPIO='14', PICO_TM1637_ENABLE='0'))
        for pin in ('0', '3', '4', '14', '16', '22', '24', '28'):
            with self.subTest(pin=pin), self.assertRaises(ValueError):
                self.render(CARGO_FEATURE_WWVB='1', PICO_WWVB_GPIO=pin)
        with self.assertRaisesRegex(ValueError, 'requires PICO_HTTP_SERVER_ENABLE=1'):
            self.render(CARGO_FEATURE_WWVB='1', PICO_HTTP_SERVER_ENABLE='0')

    def test_wwvb_eeprom_uses_a_seven_bit_at24c32_address(self):
        self.assertIn('const WWVB_EEPROM_ADDR: u8 = 87;', self.render())
        self.assertIn('const WWVB_EEPROM_ADDR: u8 = 80;', self.render(
            PICO_WWVB_EEPROM_ADDR='0x50'))
        for bad in ('0x4f', '0x58', '0xae', 'rtc'):
            with self.subTest(address=bad), self.assertRaises(ValueError):
                self.render(PICO_WWVB_EEPROM_ADDR=bad)

    def test_hardware_pps_trigger_requires_an_unused_header_pin(self):
        self.assertIn('None::<embassy_rp::Peri<embassy_rp::peripherals::PIN_18>>', self.render())
        output = self.render(PICO_PPS_TRIGGER_GPIO='18', PICO_GPS_PPS_PIN='19')
        self.assertIn('const GPS_PPS_GPIO: u8 = 19;', output)
        self.assertIn('Some($p.PIN_18)', output)
        for pin in ('0', '4', '14', '16', '17', '22', '23', '29', '-2', 'invalid'):
            with self.subTest(pin=pin), self.assertRaises(ValueError):
                self.render(PICO_PPS_TRIGGER_GPIO=pin)
        with self.assertRaisesRegex(ValueError, 'conflicts'):
            self.render(PICO_PPS_TRIGGER_GPIO='21', CARGO_FEATURE_WWVB='1')

    def test_receiver_utc_epoch_correction_matches_c_for_both_variants(self):
        for variant in ({}, {'CARGO_FEATURE_UBX': '1'}):
            self.assertIn('GPS_NMEA_TIME_OFFSET_SEC: i64 = 0;', self.render(**variant))
            self.assertIn('GPS_NMEA_TIME_OFFSET_SEC: i64 = -1;',
                          self.render(PICO_GPS_NMEA_TIME_OFFSET_SEC='-1', **variant))
        for bad in ('1.5', '2147483648', '-2147483649', '1 + 2'):
            with self.subTest(offset=bad), self.assertRaises(ValueError):
                self.render(PICO_GPS_NMEA_TIME_OFFSET_SEC=bad)

    def test_reference_timeout_and_recovery_controls(self):
        settings = {
            'PPS_PRESENT_TIMEOUT_US': ('1500000', '1400000', 'u64'),
            'GPS_HOLDOVER_TIMEOUT_MS': ('10000', '12500', 'u64'),
            'RTC_SQW_PRESENT_TIMEOUT_US': ('2500000', '3500000', 'u64'),
            'GNSS_RECOVERY_GOOD_PULSES': ('4', '7', 'u32'),
        }
        for name, (default, custom, ty) in settings.items():
            with self.subTest(option=name):
                self.assertIn(f'{name}: {ty} = {default};', self.render())
                self.assertIn(f'{name}: {ty} = {custom};', self.render(**{'PICO_'+name: custom}))
                with self.assertRaises(ValueError):
                    self.render(**{'PICO_'+name: '0'})

    def test_timing_and_display_pin_overrides_preserve_unique_ownership(self):
        output = self.render(CARGO_FEATURE_WWVB='1', PICO_WWVB_GPIO='16',
                             PICO_GPS_PPS_PIN='8', PICO_RTC_SQW_PIN='27',
                             PICO_RTC_32KHZ_GPIO='22', PICO_TM1637_CLK_PIN='11',
                             PICO_TM1637_DIO_PIN='12')
        self.assertIn('const RTC_SQW_GPIO: usize = 27;', output)
        self.assertIn('($p.PIN_8, $p.PIN_27, Some($p.PIN_22))', output)
        self.assertIn('($p.PIN_11, $p.PIN_12)', output)
        self.assertIn('($p.PWM_SLICE0, $p.PIN_16, $p.PIN_17)', output)
        for pin in ('0', '4', '14', '17', '22', '24', '29'):
            with self.subTest(pin=pin), self.assertRaises(ValueError):
                self.render(PICO_GPS_PPS_PIN=pin)
        self.assertIn('($p.PIN_14, $p.PIN_17, Some($p.PIN_22))', self.render(
            PICO_TM1637_ENABLE='0', PICO_GPS_PPS_PIN='14'))
        self.assertIn('const RTC_32K_ENABLE: bool = false;', self.render(
            PICO_RTC_32KHZ_GPIO='-1', PICO_GPS_PPS_PIN='22'))

    def test_bad_broadcast_settings_fail(self):
        for key,value in [('PICO_HEALTH_BROADCAST_ENABLE','2'),('PICO_HEALTH_BROADCAST_CRC','-1'),
                          ('PICO_HEALTH_BROADCAST_PORT','0'),('PICO_HEALTH_BROADCAST_PORT','65536')]:
            with self.subTest(key=key),self.assertRaises(ValueError):
                self.render(**{key:value})

class WifiConfigurationTests(unittest.TestCase):
    def test_quoted_cmake_string_decodes_one_layer(self):
        self.assertEqual(build.cmake_string('"test network"'), 'test network')
        self.assertEqual(build.cmake_string(r'"path\\name \"quote\""'), 'path\\name "quote"')

    def test_unquoted_value_is_preserved(self):
        self.assertEqual(build.cmake_string('test network'), 'test network')
        self.assertEqual(build.cmake_string(' test network '), ' test network ')

    def test_invalid_quotes_fail_without_showing_credentials(self):
        private = '"synthetic-secret-with-no-ending-quote'
        with self.assertRaises(SystemExit) as error:
            build.cmake_string(private)
        self.assertNotIn(private, str(error.exception))

    def test_environment_values_override_cache_without_quote_stripping(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cache = root / 'build-l76k-webfix/CMakeCache.txt'
            cache.parent.mkdir()
            cache.write_text('WIFI_SSID:STRING="cache-network"\nWIFI_PASSWORD:STRING="cache-password"\n')
            with patch.object(build, 'ROOT', root), patch.dict(os.environ, {}, clear=True):
                imported = build.environment()
                self.assertEqual(imported['PICO_WIFI_SSID'], 'cache-network')
                self.assertEqual(imported['PICO_WIFI_PASSWORD'], 'cache-password')
            overrides = {'PICO_WIFI_SSID': '"literal-quotes"', 'PICO_WIFI_PASSWORD': 'explicit-password'}
            with patch.object(build, 'ROOT', root), patch.dict(os.environ, overrides, clear=True):
                imported = build.environment()
                self.assertEqual(imported['PICO_WIFI_SSID'], overrides['PICO_WIFI_SSID'])
                self.assertEqual(imported['PICO_WIFI_PASSWORD'], overrides['PICO_WIFI_PASSWORD'])

if __name__ == '__main__':
    unittest.main()
