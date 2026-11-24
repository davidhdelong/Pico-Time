#include "p4_update.h"
#include <string.h>

static uint16_t le16(const uint8_t *p) { return (uint16_t)(p[0] | (uint16_t)p[1]<<8); }
static uint32_t le32(const uint8_t *p) {
    return (uint32_t)p[0] | (uint32_t)p[1]<<8 | (uint32_t)p[2]<<16 | (uint32_t)p[3]<<24;
}
const char *p4_update_check(const uint8_t *p, size_t n, size_t size,
                            size_t capacity, unsigned receiver, unsigned revision) {
    if (!p || n<P4_UPDATE_PREFIX_SIZE || size<P4_UPDATE_PREFIX_SIZE+33u)
        return "Application image is too short";
    if (size>capacity) return "Application image exceeds the update slot";
    if (p[0]!=0xe9 || !p[1] || p[1]>16 || le16(p+12)!=0x12 || p[23]!=1 ||
        le32(p+28)<288 || le32(p+32)!=0xabcd5432 ||
        memcmp(p+80,"pico_time_p4",13))
        return "Upload the P4 application .bin, not a factory image or UF2";
    unsigned min=le16(p+15), max=le16(p+17);
    if (revision<min || (max && max!=65535 && revision>max))
        return "Image does not support this P4 silicon revision";
    if (memcmp(p+288,"PICO_TIME_P4_OTA",16) || le32(p+304)!=1 ||
        le32(p+312)!=P4_UPDATE_LAYOUT || le32(p+316)!=0)
        return "Image has no compatible P4 update identity/layout";
    if (le32(p+308)!=receiver) return "Image uses the wrong GPS receiver variant";
    return NULL;
}
bool p4_update_key_matches(const char *expected, const char *supplied, size_t size) {
    if (!expected || !supplied || size!=P4_UPDATE_KEY_SIZE) return false;
    unsigned diff=0;
    for (size_t i=0;i<P4_UPDATE_KEY_SIZE;++i) diff|=(unsigned char)expected[i]^(unsigned char)supplied[i];
    return diff==0;
}
