#include "gnss.h"
#include "board.h"
#include <stdio.h>
#include "../../gps_validation.h"
#include <string.h>
#include <ctype.h>

static bool calendar(int y, int m, int d, int h, int min, int sec, int64_t *epoch) {
    static const unsigned days[] = {31,28,31,30,31,30,31,31,30,31,30,31};
    if (y < 2000 || y > 2099 || m < 1 || m > 12 || d < 1 ||
        d > (int)(days[m - 1] + (m == 2 && y % 4 == 0)) ||
        h < 0 || h > 23 || min < 0 || min > 59 || sec < 0 || sec > 59) return false;
    int64_t n = 10957;
    for (int yr = 2000; yr < y; ++yr) n += 365 + (yr % 4 == 0);
    for (int mo = 1; mo < m; ++mo) n += days[mo - 1] + (mo == 2 && y % 4 == 0);
    *epoch = (n + d - 1) * 86400 + h * 3600 + min * 60 + sec;
    return true;
}
static int hex(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    return -1;
}
static int two(const char *p) { return isdigit((unsigned char)p[0]) && isdigit((unsigned char)p[1]) ? (p[0]-'0')*10+p[1]-'0' : -1; }
static bool coordinate(const char *raw, const char *hemi, bool lat, double *out) {
    if (!raw || !*raw || !hemi || strlen(hemi) != 1) return false;
    char *end; double v = strtod(raw, &end), limit = lat ? 90 : 180;
    if (*end || !isfinite(v) || v < 0 || v > limit * 100) return false;
    int deg = (int)(v / 100); double minutes = v - deg * 100;
    if (minutes >= 60 || (lat ? (*hemi != 'N' && *hemi != 'S') : (*hemi != 'E' && *hemi != 'W'))) return false;
    *out = (deg + minutes / 60) * ((*hemi == 'S' || *hemi == 'W') ? -1 : 1);
    return true;
}
bool p4_gnss_nmea(char *line, p4_gnss_t *o) {
    memset(o, 0, sizeof(*o));
    if (!line || line[0] != '$') return false;
    char *star = strchr(line, '*');
    if (!star || strlen(star) != 3 || hex(star[1]) < 0 || hex(star[2]) < 0) return false;
    unsigned sum = 0; for (char *p = line + 1; p < star; ++p) sum ^= (unsigned char)*p;
    if (sum != (unsigned)(hex(star[1]) * 16 + hex(star[2]))) return false;
    *star = 0; char *fields[24] = {line}; unsigned n = 1;
    for (char *p = line; *p && n < 24; ++p) if (*p == ',') { *p = 0; fields[n++] = p + 1; }
    if (strlen(fields[0]) != 6) return false;
    if (!strcmp(fields[0] + 3, "RMC") && n >= 10) {
        o->fix = !strcmp(fields[2], "A");
        if (strlen(fields[1]) < 6 || strlen(fields[9]) != 6) return false;
        int yy = two(fields[9] + 4);
        o->time_valid = o->fix && yy >= 0 && calendar(2000 + yy, two(fields[9] + 2), two(fields[9]),
            two(fields[1]), two(fields[1] + 2), two(fields[1] + 4), &o->epoch_s);
        o->position_valid = o->fix && coordinate(fields[3], fields[4], true, &o->latitude) &&
            coordinate(fields[5], fields[6], false, &o->longitude);
        return true;
    }
    if (!strcmp(fields[0] + 3, "GGA") && n >= 10) {
        float fix = gps_number_or_unknown(fields[6], 0), sats = gps_number_or_unknown(fields[7], 0);
        o->fix = fix >= 1 && fix <= 8;
        o->satellites = sats >= 0 && sats <= 99 ? (unsigned)sats : 0;
        o->satellites_valid = true;
        o->position_valid = o->fix && coordinate(fields[2], fields[3], true, &o->latitude) &&
            coordinate(fields[4], fields[5], false, &o->longitude);
        return true;
    }
    return false;
}
bool p4_gnss_ubx(const ubx_frame_t *f, p4_gnss_t *o) {
    ubx_nav_pvt_t p;
    memset(o, 0, sizeof(*o));
    if (!ubx_decode_nav_pvt(f, &p)) return false;
    o->fix = (p.flags & 1u) && p.fix_type >= 2; o->satellites = p.satellites; o->satellites_valid = true;
    o->time_valid = o->fix && (p.valid & 7u) == 7u && calendar(p.year,p.month,p.day,p.hour,p.min,p.sec,&o->epoch_s);
    o->latitude = p.latitude_1e7 / 1e7; o->longitude = p.longitude_1e7 / 1e7;
    o->position_valid = o->fix && p.latitude_1e7 >= -900000000 && p.latitude_1e7 <= 900000000 &&
        p.longitude_1e7 >= -1800000000 && p.longitude_1e7 <= 1800000000;
    return true;
}
bool p4_gnss_timeutc(const ubx_frame_t *frame, const ubx_tim_tp_t *pulse,
                     uint64_t pulse_ns, int64_t *epoch) {
    if (frame->cls != 0x01 || frame->id != 0x21 || frame->len != 20 ||
        !pulse_ns || frame->first_byte_ns < pulse_ns ||
        frame->first_byte_ns - pulse_ns >= 1500000000ULL ||
        (pulse->flags & 0x23) != 0x03 || (pulse->ref_info >> 4) != 3 ||
        pulse->tow_ms >= 604800000 || pulse->tow_ms % 1000 || pulse->tow_sub_ms)
        return false;

    const uint8_t *data = frame->payload;
    if ((data[19] & 0xf7) != 0x37) return false; /* USNO, valid TOW/week/UTC. */
    uint32_t tow_ms = 0, accuracy_ns = 0, fraction = 0;
    for (unsigned i = 0; i < 4; ++i) {
        tow_ms |= (uint32_t)data[i] << (8*i);
        accuracy_ns |= (uint32_t)data[4+i] << (8*i);
        fraction |= (uint32_t)data[8+i] << (8*i);
    }
    int32_t nano = (int32_t)fraction;
    if (tow_ms >= 604800000 || tow_ms % 1000 || !accuracy_ns || accuracy_ns > 1000000 ||
        nano < -1000000 || nano > 1000000 ||
        !calendar(data[12] | data[13] << 8, data[14], data[15],
                  data[16], data[17], data[18], epoch))
        return false;

    /* TIM-TP describes the upcoming pulse. UART ordering permits its
     * latest report to label either this navigation epoch or the next. */
    int64_t pulse_epoch = 315964800LL + (int64_t)pulse->week * 604800 + pulse->tow_ms / 1000;
    return pulse_epoch == *epoch || pulse_epoch == *epoch + 1;
}

/* NMEA-PUBX-CONFIG can reopen UBX input/output on a NMEA-only UART.
 * It retains the current baud and does not issue a save or reset command. */
size_t p4_gnss_ubx_uart_config(char *out, size_t capacity) {
    if (!out || !capacity) return 0;
    char body[80];int n=snprintf(body,sizeof(body),"PUBX,41,1,0003,0003,%u,0",(unsigned)P4_UBX_BAUD);
    if (n<0 || n>=(int)sizeof(body)) return 0;
    unsigned ck=0;for (int i=0;i<n;++i) ck^=(unsigned char)body[i];
    n=snprintf(out,capacity,"$%s*%02X\r\n",body,ck);
    return n>0 && (size_t)n<capacity ? (size_t)n : 0;
}
static const struct {uint32_t key, value; unsigned size;} settings[] = {
        {0x10740001,1,1}, /* UART1 UBX output */
        {0x20910007,1,1}, /* NAV-PVT every navigation epoch */
        {0x20910039,P4_NAV_DOP_PERIOD_S,1}, /* NAV-DOP UART1 */
        {0x20910016,1,1}, /* NAV-SAT UART1 */
        {0x2091017e,1,1}, /* TIM-TP UART1; validity-gated pulse correction */
        {0x30210001,1000,2}, {0x30210002,1,2}, /* 1 Hz navigation */
        {0x20110021,2,1}, /* Stationary */
        {0x2011001c,3,1}, /* UTC(USNO) */
        {0x20910066,1,1}, /* NAV-CLOCK */
        {0x2091005c,1,1}, /* NAV-TIMEUTC */
        {0x20910048,1,1}, /* NAV-TIMEGPS */
        {0x20050023,0,1}, {0x20050030,1,1}, /* period and length units */
        {0x40050002,1000000,4}, {0x40050003,1000000,4},
        {0x40050004,0,4}, {0x40050005,100000,4},
        {0x10050007,1,1}, {0x10050008,1,1}, {0x10050009,1,1},
        {0x1005000a,1,1}, {0x1005000b,1,1}, {0x2005000c,0,1} /* UTC */
    };

#define SETTING_COUNT (sizeof(settings)/sizeof(settings[0]))

/* GPS stays enabled for the configured USNO UTC reference. */
static const uint32_t constellation_keys[] = {
    0x1031001f, 0x10310021, 0x10310022, 0x10310024, 0x10310020, 0x10310026,
};
#define CONSTELLATION_COUNT (sizeof(constellation_keys)/sizeof(constellation_keys[0]))

size_t p4_gnss_ubx_profile(uint8_t *out, size_t capacity, unsigned mask) {
    size_t payload = 4;
    for (unsigned i = 0; i < sizeof(settings)/sizeof(settings[0]); ++i) payload += 4 + settings[i].size;
    if (mask) payload += CONSTELLATION_COUNT * 5;
    if (!out || capacity < payload + 8) return 0;
    out[0]=0xb5;out[1]=0x62;out[2]=0x06;out[3]=0x8a;
    out[4]=(uint8_t)payload;out[5]=(uint8_t)(payload>>8);
    out[6]=0;out[7]=1;out[8]=0;out[9]=0;
    size_t pos=10;
    for (unsigned i=0;i<sizeof(settings)/sizeof(settings[0]);++i) {
        for (unsigned j=0;j<4;++j) out[pos++]=(uint8_t)(settings[i].key>>(j*8));
        for (unsigned j=0;j<settings[i].size;++j) out[pos++]=(uint8_t)(settings[i].value>>(j*8));
    }
    if (mask) for (size_t i = 0; i < CONSTELLATION_COUNT; ++i) {
        for (unsigned j = 0; j < 4; ++j) out[pos++] = (uint8_t)(constellation_keys[i] >> (8*j));
        out[pos++] = (mask >> i) & 1u;
    }
    uint8_t a=0,b=0;for (size_t i=2;i<pos;++i) {a+=out[i];b+=a;}
    out[pos++]=a;out[pos++]=b;return pos;
}
size_t p4_gnss_ubx_config(uint8_t *out, size_t capacity) {
    return p4_gnss_ubx_profile(out, capacity, 0);
}

size_t p4_gnss_ubx_config_poll(uint8_t *out, size_t capacity, unsigned mask) {
    const size_t payload = 4 + 4 * (SETTING_COUNT + (mask ? CONSTELLATION_COUNT : 0));
    if (!out || capacity < payload + 8) return 0;
    const uint8_t header[] = {0xb5, 0x62, 6, 0x8b, (uint8_t)payload, 0, 0, 0, 0, 0};
    memcpy(out, header, sizeof(header));
    size_t pos = sizeof(header);
    for (size_t i = 0; i < SETTING_COUNT; ++i)
        for (unsigned byte = 0; byte < 4; ++byte)
            out[pos++] = (uint8_t)(settings[i].key >> (8 * byte));
    if (mask) for (size_t i = 0; i < CONSTELLATION_COUNT; ++i)
        for (unsigned j = 0; j < 4; ++j) out[pos++] = (uint8_t)(constellation_keys[i] >> (8*j));
    uint8_t a = 0, b = 0;
    for (size_t i = 2; i < pos; ++i) { a += out[i]; b += a; }
    out[pos++] = a;
    out[pos++] = b;
    return pos;
}

bool p4_gnss_profile_readback(const ubx_frame_t *frame, bool require_values, unsigned mask) {
    if (frame->cls != 6 || frame->id != 0x8b || frame->len < 4 ||
        frame->payload[0] != 1 || frame->payload[1] || frame->payload[2] || frame->payload[3])
        return false;
    bool seen[SETTING_COUNT + CONSTELLATION_COUNT] = {0};
    size_t count = SETTING_COUNT + (mask ? CONSTELLATION_COUNT : 0);
    size_t pos = 4;
    for (size_t n = 0; n < count; ++n) {
        if (frame->len - pos < 4) return false;
        uint32_t key = 0, value = 0;
        for (unsigned byte = 0; byte < 4; ++byte)
            key |= (uint32_t)frame->payload[pos++] << (8 * byte);
        size_t i = 0;
        while (i < SETTING_COUNT && settings[i].key != key) ++i;
        while (i < count && i >= SETTING_COUNT && constellation_keys[i - SETTING_COUNT] != key) ++i;
        if (i == count || seen[i]) return false;
        size_t width = i < SETTING_COUNT ? settings[i].size : 1;
        uint32_t expected = i < SETTING_COUNT ? settings[i].value : (mask >> (i - SETTING_COUNT)) & 1u;
        if (frame->len - pos < width) return false;
        seen[i] = true;
        for (unsigned byte = 0; byte < width; ++byte)
            value |= (uint32_t)frame->payload[pos++] << (8 * byte);
        if (require_values && value != expected) return false;
    }
    return pos == frame->len;
}

bool p4_gnss_config_readback(const ubx_frame_t *frame, bool require_values) {
    return p4_gnss_profile_readback(frame, require_values, 0);
}

bool p4_gnss_config_ack(const ubx_frame_t *f, bool *accepted) {
    if (f->cls != 5 || (f->id != 0 && f->id != 1) || f->len != 2 ||
        f->payload[0] != 6 || f->payload[1] != 0x8a) return false;
    *accepted = f->id == 1;
    return true;
}

bool p4_gnss_diagnostics_ubx(p4_gnss_diagnostics_t *d, const ubx_frame_t *f, uint64_t now) {
    if (f->cls == 0x27 && f->id == 0x09) {
        uint8_t flags;
        if (f->len == 12 && f->payload[0] == 1) {
            flags = f->payload[4];
        } else if (f->len >= 4 && f->payload[0] == 2 &&
                   f->len == 4u + 4u * f->payload[3]) {
            flags = f->payload[1];
        } else if (f->len >= 4 && f->payload[0] == 3 &&
                   f->len >= 4u + 4u * f->payload[3]) {
            /* Version 3 retains the version 2 signal-security header. */
            flags = f->payload[1];
        } else {
            return false;
        }
        d->jamming_enabled = (flags & 1u) != 0;
        d->jamming_state = (flags >> 1) & 3u;
        d->sec_sig_ns = now;
        return true;
    }
    ubx_nav_sat_summary_t satellites;
    ubx_tim_tp_t pulse;
    ubx_nav_pvt_t p;
    if (ubx_decode_nav_sat(f,&satellites)) {
        d->satellites=satellites;d->satellite_ns=now;d->satellite_valid=true;++d->nav_sat_messages;
        return true;
    }
    if (ubx_decode_tim_tp(f,&pulse)) {
        d->pulse=pulse;d->pulse_ns=now;d->pulse_valid=true;++d->tim_tp_messages;
        return true;
    }
    if (ubx_decode_nav_dop(f,&d->nav_dop)) {
        d->nav_dop_ns=now;
        return true;
    }
    if (ubx_decode_nav_pvt(f,&p)) {
        d->nav_pvt_ns = now;
        d->nav_pvt_fix_type = p.fix_type;
        d->nav_pvt_fix_ok = (p.flags & 1u) != 0;
        d->pdop=p.pdop_100/100.0;d->dop_ns=now;
        d->dop_valid=(p.flags&1u) && p.fix_type>=2 && p.pdop_100>0;
        d->hdop_valid=false; /* NAV-PVT supplies PDOP, not HDOP. */
        return true;
    }
    return false;
}
static bool number(const char *s, double maximum, double *value) {
    if (!s || !*s) return false;
    char *end;double v=strtod(s,&end);
    if (*end || !isfinite(v) || v<0 || v>maximum) return false;
    *value=v;return true;
}
static bool integer(const char *s, unsigned maximum, unsigned *out) {
    if (!s || !*s) return false;
    unsigned v=0;
    for (;*s;++s) {
        if (*s<'0' || *s>'9' || v>maximum/10) return false;
        v=v*10+(unsigned)(*s-'0');if(v>maximum)return false;
    }
    *out=v;return true;
}
bool p4_gnss_diagnostics_nmea(p4_gnss_diagnostics_t *d, const char *line, uint64_t now) {
    char copy[192];size_t len=strlen(line);
    if (len>=sizeof(copy) || len<9 || line[0]!='$') return false;
    memcpy(copy,line,len+1);
    char *star=strchr(copy,'*');
    if (!star || strlen(star)!=3 || hex(star[1])<0 || hex(star[2])<0) return false;
    unsigned sum=0;for(char *p=copy+1;p<star;++p)sum^=(unsigned char)*p;
    if(sum!=(unsigned)(hex(star[1])*16+hex(star[2])))return false;
    *star=0;char *f[32]={copy};unsigned n=1;
    for(char *p=copy;*p && n<32;++p)if(*p==','){*p=0;f[n++]=p+1;}
    if(strlen(f[0])!=6)return false;
    if(!strcmp(f[0]+3,"GSA") && n>=18) {
        double pdop,hdop,vdop;unsigned mode;
        if(!integer(f[2],3,&mode) || mode<1)return false;
        ++d->gsa_messages;d->dop_ns=now;
        d->dop_valid=mode>=2 && number(f[15],999,&pdop) && pdop>0 &&
            number(f[16],999,&hdop) && hdop>0 && number(f[17],999,&vdop) && vdop>0;
        d->hdop_valid=d->dop_valid;
        if(d->dop_valid){d->pdop=pdop;d->hdop=hdop;d->vdop=vdop;}
        return true;
    }
    if(!strcmp(f[0]+3,"GSV") && n>=4) {
        unsigned parts,part,total;
        if(!integer(f[1],32,&parts) || !parts || !integer(f[2],32,&part) || !part || part>parts ||
            !integer(f[3],255,&total) || parts!=(total ? (total+3)/4 : 1))return false;
        const char *talkers[]={"GP","GL","GA","GB","GQ","GN","GI"};int index=-1;
        for(unsigned i=0;i<7;++i)if(!strncmp(f[0]+1,talkers[i],2))index=(int)i;
        if(!strncmp(f[0]+1,"BD",2))index=3;
        if(index<0)return false;
        p4_gsv_t *g=&d->gsv[index];
        unsigned in_part=total>(part-1)*4 ? total-(part-1)*4 : 0;
        if(in_part>4)in_part=4;
        if(n<4+in_part*4)return false;
        ++d->gsv_messages;
        if(part==1){g->parts=parts;g->next=1;g->pending_total=total;g->started_ns=now;}
        if(now<g->started_ns || now-g->started_ns>=3000000000ULL){g->next=0;return false;}
        if(g->next!=part || g->parts!=parts || g->pending_total!=total){g->next=0;return false;}
        ++g->next;
        if(part==parts){g->total=total;g->updated_ns=now;g->complete=true;g->next=0;}
        return true;
    }
    return false;
}
bool p4_gnss_gsv_summary(const p4_gnss_diagnostics_t *d, uint64_t now, ubx_nav_sat_summary_t *out) {
    memset(out,0,sizeof(*out));bool valid=false;
    /* Mixed GN and individual talker totals overlap. Prefer a fresh mixed
     * total; never add it to the individual constellation totals. */
    const p4_gsv_t *mixed=&d->gsv[5];
    if(mixed->complete && now>=mixed->updated_ns && now-mixed->updated_ns<10000000000ULL) {
        out->total=(uint8_t)mixed->total;return true;
    }
    for(unsigned i=0;i<7;++i) {
        const p4_gsv_t *g=&d->gsv[i];
        if(i==5 || !g->complete || now<g->updated_ns || now-g->updated_ns>=10000000000ULL)continue;
        valid=true;unsigned total=out->total+g->total;out->total=total>255 ? 255 : (uint8_t)total;
        switch(i){
        case 0:out->gps_total=(uint8_t)g->total;break;
        case 1:out->glonass_total=(uint8_t)g->total;break;
        case 2:out->galileo_total=(uint8_t)g->total;break;
        case 3:out->beidou_total=(uint8_t)g->total;break;
        case 4:out->qzss_total=(uint8_t)g->total;break;
        default:break;
        }
    }
    return valid;
}
