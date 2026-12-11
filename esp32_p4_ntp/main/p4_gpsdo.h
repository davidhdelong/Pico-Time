#pragma once

#include <stdint.h>
#include "esp_http_server.h"
#include "driver/i2c_master.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"

/* A qualified estimate of local nanoseconds counted per GPS second, or zero. */
esp_err_t p4_gpsdo_start(httpd_handle_t http, uint32_t (*gps_period)(void),
                         i2c_master_dev_handle_t eeprom, SemaphoreHandle_t eeprom_mutex);
