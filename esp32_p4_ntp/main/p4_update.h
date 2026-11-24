#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define P4_UPDATE_PREFIX_SIZE 320u
#define P4_UPDATE_LAYOUT 1u
#define P4_UPDATE_KEY_SIZE 64u
#define P4_UPDATE_SLOT_SIZE 0x1e0000u
#define P4_UPDATE_GNSS_LIVE 1u
#define P4_UPDATE_PPS_LIVE 2u
#define P4_UPDATE_NTP_LIVE 4u
#define P4_UPDATE_ALL_LIVE 7u

/* Follows the 256-byte ESP application descriptor in the first image segment. */
typedef struct {
    char magic[16];
    uint32_t schema, receiver, layout, reserved;
} p4_update_identity_t;
extern const p4_update_identity_t p4_ota_identity;

/* Structural/compatibility checks before erasing anything. IDF subsequently
 * verifies the complete image checksum and appended SHA-256 in esp_ota_end. */
const char *p4_update_check(const uint8_t *prefix, size_t count, size_t image_size,
                            size_t slot_size, unsigned receiver, unsigned revision);
bool p4_update_key_matches(const char *expected, const char *supplied, size_t size);
