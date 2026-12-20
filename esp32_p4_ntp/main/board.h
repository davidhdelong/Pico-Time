#pragma once
/* Waveshare ESP32-P4-ETH / ESP32-P4-POE-ETH schematic, not the C6 monitor.
 * GPS and RTC 32k use accessible header pins, avoiding RMII/flash/console.
 * SQW is disabled; GPIO2 is exclusively the 32.768 kHz input. */
#define P4_GPS_RX 5
#define P4_GPS_TX 4
#define P4_GPS_PPS 14
#define P4_GPS_RESET 54
/* Unused output on the Waveshare P4 Ethernet header. */
#define P4_GPSDO_GPIO 15
#define P4_UBX_BAUD 38400
#define P4_RTC_SDA 7
#define P4_RTC_SCL 8
#define P4_RTC_SQW (-1)
#define P4_RTC_32K 2
#define P4_ETH_PHY_RESET 51
#define P4_ETH_MDC 31
#define P4_ETH_MDIO 52
#define P4_TIMER_HZ 10000000u
#define P4_TICK_NS 100u
_Static_assert(P4_RTC_32K != P4_GPS_RX && P4_RTC_32K != P4_GPS_TX &&
    P4_RTC_32K != P4_GPS_PPS && P4_RTC_32K != P4_RTC_SDA &&
    P4_RTC_32K != P4_RTC_SCL && P4_RTC_32K != P4_RTC_SQW,
    "RTC 32k must have its own input pin");
#if defined(RTC_32KHZ_GPIO) && RTC_32KHZ_GPIO >= 0
_Static_assert(RTC_32KHZ_GPIO == P4_RTC_32K,"RTC filter and PCNT pin configuration differ");
#endif
