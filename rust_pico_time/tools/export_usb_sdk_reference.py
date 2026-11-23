"""Extract the installed Pico SDK reset callback for native comparison only."""
from pathlib import Path
import sys

sdk, output = map(Path, sys.argv[1:])
source = (sdk/'src/rp2_common/pico_usb_reset/usb_reset.c').read_text()
start = source.index('bool usb_reset_interface_control_xfer_cb(')
end = source.index('\nbool usb_reset_interface_xfer_cb(', start)
prefix = '''
#include <stdint.h>
#include <stdbool.h>
#include <stdio.h>
#define __unused __attribute__((unused))
#define CONTROL_STAGE_SETUP 0
#define PICO_USB_RESET_SUPPORT_RESET_TO_BOOTSEL 1
#define PICO_USB_RESET_SUPPORT_RESET_TO_FLASH_BOOT 1
#define PICO_USB_RESET_BOOTSEL_FIXED_ACTIVITY_LED 0
#define PICO_USB_RESET_BOOTSEL_INTERFACE_DISABLE_MASK 0
#define PICO_USB_RESET_RESET_TO_FLASH_DELAY_MS 100
#define RESET_REQUEST_BOOTSEL 1
#define RESET_REQUEST_FLASH 2
typedef struct { uint8_t bRequest; uint16_t wValue,wIndex; } tusb_control_request_t;
static uint8_t itf_num=2;
static uint32_t result[3];
static void rom_reset_usb_boot_extra(int pin,uint32_t mask,bool active_low) {
    result[0]=(uint32_t)pin;result[1]=mask;result[2]=active_low;
}
static void watchdog_reboot(int pc,int sp,int delay) {(void)pc;(void)sp;(void)delay;}
'''
suffix = '''
int main(void) {
    for (uint32_t value=0;value<=65535;value++) {
        tusb_control_request_t request={1,(uint16_t)value,2};
        (void)usb_reset_interface_control_xfer_cb(0,CONTROL_STAGE_SETUP,&request);
        for (unsigned i=0;i<3;i++) for (unsigned b=0;b<4;b++)
            if (putchar((int)((result[i]>>(8*b))&255))==EOF) return 1;
    }
    return 0;
}
'''
output.write_text(prefix+source[start:end]+suffix)
