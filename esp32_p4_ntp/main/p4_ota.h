#pragma once
#include "esp_http_server.h"
#include "p4_update.h"

/* Init before ADC/radio users; failure disables uploads without breaking time. */
void p4_ota_init(void);
bool p4_ota_authenticated(httpd_req_t *req);
esp_err_t p4_ota_register(httpd_handle_t server);
void p4_ota_heartbeat(unsigned task);
/* Explicit serial command only. Never expose this key through HTTP/logging. */
void p4_ota_print_key(void);
