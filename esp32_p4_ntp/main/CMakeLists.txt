set(ROOT "${CMAKE_CURRENT_LIST_DIR}/../..")
if(P4_GPSDO)
    set(gpsdo_source p4_gpsdo.c)
    set(gpsdo_page gpsdo.html)
endif()
if(P4_PPS_LOOPBACK AND P4_GPSDO)
    message(FATAL_ERROR "PPS loopback and GPSDO share GPIO15")
endif()
if(P4_PPS_LOOPBACK)
    set(loopback_source p4_pps_loopback.c)
endif()
idf_component_register(SRCS ${loopback_source} ${gpsdo_source} "main.c" "p4_clock.c" "p4_stability.c" "p4_phase.c" "p4_regression.c" "p4_history.c" "p4_broadcast.c" "gnss.c" "p4_rtc.c" "p4_update.c" "p4_ota.c" "p4_net_time.c" "p4_interleave.c" "p4_hwntp.c" "p4_ptp_core.c" "p4_ptp.c"
    "${ROOT}/rtc_32k.c" "${ROOT}/ubx.c" "${ROOT}/rtc_holdover.c" "${ROOT}/ntp_uncertainty.c"
    EMBED_TXTFILES ${gpsdo_page} "dashboard.html" "ptp.html" "gnss.html"
    INCLUDE_DIRS "."
    PRIV_REQUIRES esp_psram esp_driver_i2s esp_driver_mcpwm esp_hal_emac
    REQUIRES esp_eth esp_netif esp_event esp_http_server esp_driver_gpio
             esp_driver_gptimer esp_driver_uart esp_driver_i2c esp_driver_pcnt esp_timer esp_system esp_hw_support app_update nvs_flash bootloader_support esp_app_format)
if(NOT DEFINED P4_GNSS_UBX)
    set(P4_GNSS_UBX 0)
endif()
if(NOT P4_GNSS_UBX MATCHES "^[01]$")
    message(FATAL_ERROR "P4_GNSS_UBX must be 0 (L76K) or 1 (UBX)")
endif()
if(NOT DEFINED P4_NTP_BROADCAST)
    set(P4_NTP_BROADCAST 0)
endif()
if(NOT P4_NTP_BROADCAST MATCHES "^[01]$")
    message(FATAL_ERROR "P4_NTP_BROADCAST must be 0 (off) or 1 (on)")
endif()
target_compile_definitions(${COMPONENT_LIB} PRIVATE P4_FAST_MAP=$<BOOL:${P4_FAST_MAP}> P4_EMAC_STEER=$<BOOL:${P4_EMAC_STEER}> P4_PPS_LOOPBACK=$<BOOL:${P4_PPS_LOOPBACK}> P4_GPSDO=$<BOOL:${P4_GPSDO}> P4_NTP_BROADCAST=${P4_NTP_BROADCAST} P4_GNSS_UBX=${P4_GNSS_UBX} RTC_32K_HOST_TEST=1 RTC_32KHZ_GPIO=2)
target_compile_options(${COMPONENT_LIB} PRIVATE -Wall -Wextra -Werror)

# Keep the fixed-offset receiver/layout identity in every application image.
target_link_libraries(${COMPONENT_LIB} INTERFACE "-u p4_ota_identity")
