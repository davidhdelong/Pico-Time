#include <assert.h>
#include <stdio.h>
#include <string.h>
#include "p4_ptp_core.h"

static void utc_tai(void) {
    const int64_t epoch = 1796400000;
    p4_clock_view_t v = {.now_ns=1000000000,.utc_rate=1,.sample.time={.valid=true,.unix_sec=epoch,.fraction=0}};
    p4_ptp_stamp_t t;
    assert(!p4_ptp_stamp(&v, v.now_ns, 0, &t));
    assert(p4_ptp_stamp(&v, v.now_ns-10, 37, &t));
    assert(t.seconds == epoch+36 && t.nanoseconds == 999999990);
    v.sample.time.fraction=0xe0000000;
    assert(p4_ptp_stamp(&v,v.now_ns+125000001,37,&t));
    assert(t.seconds == epoch+38 && t.nanoseconds == 1);
    assert(!p4_ptp_stamp(&v, v.now_ns-250000001, 37, &t));
    p4_ptp_encode_stamp((uint8_t[10]){0},t);
    uint8_t bytes[10];
    p4_ptp_encode_stamp(bytes,(p4_ptp_stamp_t){.seconds=0x123456789abc,.nanoseconds=0x12345678});
    assert(!memcmp(bytes,(uint8_t[]){0x12,0x34,0x56,0x78,0x9a,0xbc,0x12,0x34,0x56,0x78},10));
    v.sample.time.unix_sec=2208988800LL;
    assert(p4_ptp_stamp(&v,v.now_ns,37,&t) && t.seconds==2208988837LL);
    v.sample.time.unix_sec=1500000000;
    assert(!p4_ptp_stamp(&v,v.now_ns,37,&t));
}

static void leap_metadata(void) {
    const int64_t boundary=315964800LL+(2450*7LL+7)*86400;
    p4_ptp_config_t c=p4_ptp_defaults();
    p4_ptp_leap_t ls={0};
    uint8_t msg[24]={0};
    msg[8]=2;msg[9]=18;msg[10]=2;msg[11]=1;msg[12]=60;msg[16]=0x92;msg[17]=0x09;msg[18]=7;msg[23]=3;
    assert(!p4_ptp_offset(&c,&ls,boundary-60));
    assert(p4_ptp_timels(msg,sizeof(msg),boundary-60,&ls));
    assert(ls.offset==37 && ls.event_epoch==boundary && ls.valid_until==boundary);
    assert(p4_ptp_leap_flag(&ls,boundary-60)==1 && p4_ptp_leap_flag(&ls,boundary-86401)==0);
    assert(p4_ptp_offset(&c,&ls,boundary-3)==37 && !p4_ptp_offset(&c,&ls,boundary-2));
    assert(!p4_ptp_timels(msg,sizeof(msg),boundary-60+1024LL*7*86400,&ls));
    msg[11]=0xff;
    assert(p4_ptp_timels(msg,sizeof(msg),boundary-60,&ls));
    assert(p4_ptp_leap_flag(&ls,boundary-60)==2);
    msg[23]=0;assert(!p4_ptp_timels(msg,sizeof(msg),boundary-60,&ls));
    msg[23]=1;msg[9]=17;
    assert(p4_ptp_timels(msg,sizeof(msg),boundary+10,&ls));
    assert(p4_ptp_offset(&c,&ls,boundary+10)==36);
    assert(!p4_ptp_offset(&c,&ls,ls.valid_until));
    c.utc_offset=36;c.utc_valid_until=(uint32_t)(boundary+10000);
    assert(p4_ptp_config_valid(&c) && p4_ptp_offset(&c,&(p4_ptp_leap_t){0},boundary)==36);
    assert(!p4_ptp_offset(&c,&(p4_ptp_leap_t){0},c.utc_valid_until));
    c.priority1=256;
    assert(!p4_ptp_config_valid(&c));
}

static void frames_and_bmca(void) {
    const uint8_t mac[]={2,0x11,0x22,0x33,0x44,0x55};
    p4_ptp_dataset_t own={.priority1=128,.priority2=100,.clock_class=248,.accuracy=0x29,.variance=0xffff};
    p4_ptp_identity(mac,own.identity);
    assert(!memcmp(own.identity,(uint8_t[]){2,0x11,0x22,0xff,0xfe,0x33,0x44,0x55},8));
    p4_ptp_dataset_t other=own;
    other.identity[7]=0x99;
    other.priority2=110;
    p4_ptp_config_t c=p4_ptp_defaults();
    assert(!c.enabled && p4_ptp_config_valid(&c) && p4_ptp_interval(c.log_sync)==125000000);
    struct ptp_announce_s announce;
    p4_ptp_announce(&announce,&c,&other,UINT16_MAX,37,0x3c,true);
    assert(announce.gm_priority1==128 && announce.gm_priority2==110 && announce.timesource==0x20);
    assert(p4_ptp_get16(announce.header.messagelength)==64 && p4_ptp_get16(announce.utcoffset)==37);
    uint8_t frame[78]={0};
    memcpy(frame,p4_ptp_multicast,6);frame[6]=0x04;
    p4_ptp_put16(frame+12,P4_PTP_ETHERTYPE);
    memcpy(frame+14,&announce,sizeof(announce));
    struct ptp_header_s header;
    assert(p4_ptp_parse(frame,sizeof(frame),mac,0,&header));
    assert(!p4_ptp_parse(frame,77,mac,0,&header));
    assert(!p4_ptp_parse(frame,sizeof(frame),mac,1,&header));
    frame[14] |= 0x10;assert(!p4_ptp_parse(frame,sizeof(frame),mac,0,&header));frame[14] &= 0x0f;
    assert(header.version==0x02 && announce.header.controlfield==5);
    c.minor_version=1;
    assert(p4_ptp_config_valid(&c));
    p4_ptp_announce(&announce,&c,&other,UINT16_MAX,37,0x3c,true);
    assert(announce.header.version==0x12 && announce.header.controlfield==0);
    memcpy(frame+14,&announce,sizeof(announce));
    assert(p4_ptp_parse(frame,sizeof(frame),mac,0,&header) && header.version==0x12);
    frame[19]=1;
    assert(!p4_ptp_parse(frame,sizeof(frame),mac,0,&header));
    frame[19]=0;
    frame[15]=0x22;
    assert(!p4_ptp_parse(frame,sizeof(frame),mac,0,&header));
    frame[15]=0x11;
    assert(!p4_ptp_parse(frame,sizeof(frame),mac,0,&header));
    c.minor_version=2;
    assert(!p4_ptp_config_valid(&c));
    c.minor_version=-1;
    assert(!p4_ptp_config_valid(&c));
    c.minor_version=1;
    p4_ptp_election_t table={0};
    assert(p4_ptp_foreign(&table,&announce,100,3,own.identity));
    assert(!p4_ptp_foreign(&table,&announce,110,3,own.identity)); /* Duplicate cannot qualify. */
    assert(!p4_ptp_elect(&table,NULL,120,3));
    p4_ptp_put16(announce.header.sequenceid,0);
    assert(p4_ptp_foreign(&table,&announce,P4_PTP_NS,3,own.identity));
    assert(!p4_ptp_elect(&table,&own,2*P4_PTP_NS,3)); /* Equal live quality, primary wins. */
    own.accuracy=0xfe; /* Holdover cannot beat the other GNSS estimate. */
    assert(p4_ptp_elect(&table,&own,2*P4_PTP_NS,3));
    assert(!p4_ptp_elect(&table,&own,4*P4_PTP_NS,3) && table.timeouts==1);
    struct ptp_sync_s sync={0};
    p4_ptp_header(&sync.header,PTP_MSGTYPE_SYNC,sizeof(sync),&c,own.identity,UINT16_MAX);
    assert(sync.header.flags[0]==2 && sync.header.logmessageinterval==(uint8_t)-3);
    struct ptp_follow_up_s follow={0};
    p4_ptp_header(&follow.header,PTP_MSGTYPE_FOLLOW_UP,sizeof(follow),&c,own.identity,UINT16_MAX);
    assert(!memcmp(sync.header.sequenceid,follow.header.sequenceid,2));

    c.log_sync = -1;
    c.log_announce = 4;
    c.log_delay = 5;
    assert(p4_ptp_config_valid(&c));
    c.log_announce = 5;
    assert(!p4_ptp_config_valid(&c));
    c.log_announce = 4;
    c.log_delay = 6;
    assert(!p4_ptp_config_valid(&c));
}

static void receive_profile(void) {
    const uint8_t mac[] = {2, 1, 2, 3, 4, 5};
    const p4_ptp_config_t c = {.minor_version = 1};
    const p4_ptp_dataset_t gm = {.identity = {4, 1, 2, 0xff, 0xfe, 3, 4, 5}};
    uint8_t frame[84] = {0};
    memcpy(frame, p4_ptp_multicast, 6);
    frame[6] = 4;
    p4_ptp_put16(frame + 12, P4_PTP_ETHERTYPE);
    struct ptp_header_s header;
    struct ptp_delay_req_s delay = {0};
    p4_ptp_header(&delay.header, PTP_MSGTYPE_DELAY_REQ, sizeof(delay), &c, gm.identity, 7);
    memcpy(frame + 14, &delay, sizeof(delay));
    assert(p4_ptp_parse(frame, sizeof(frame), mac, 0, &header));
    frame[20] = 4; /* unicastFlag on a multicast Ethernet frame */
    assert(!p4_ptp_parse(frame, sizeof(frame), mac, 0, &header));
    frame[20] = 0;
    memcpy(frame, mac, 6);
    assert(!p4_ptp_parse(frame, sizeof(frame), mac, 0, &header));

    memcpy(frame, p4_ptp_multicast, 6);
    struct ptp_announce_s announce;
    p4_ptp_announce(&announce, &c, &gm, 8, 37, 0x3c, true);
    p4_ptp_put16(announce.header.messagelength, sizeof(frame) - 14);
    memcpy(frame + 14, &announce, sizeof(announce));
    uint8_t *tlv = frame + 14 + sizeof(announce);
    p4_ptp_put16(tlv, 0x8009); /* Optional PAD TLV. */
    p4_ptp_put16(tlv + 2, 2);
    assert(p4_ptp_parse(frame, sizeof(frame), mac, 0, &header));
    p4_ptp_put16(tlv + 2, 4);
    assert(!p4_ptp_parse(frame, sizeof(frame), mac, 0, &header));
    p4_ptp_put16(tlv + 2, 1);
    assert(!p4_ptp_parse(frame, sizeof(frame), mac, 0, &header));
    p4_ptp_put16(tlv + 2, 0);
    assert(!p4_ptp_parse(frame, sizeof(frame), mac, 0, &header)); /* Partial next TLV. */
}

static void management(void) {
    p4_ptp_config_t c = p4_ptp_defaults();
    const p4_ptp_dataset_t local = {.identity={2,3,4,0xff,0xfe,5,6,7},.priority1=128,
        .priority2=100,.clock_class=248,.accuracy=0x29,.variance=0xffff};
    const uint8_t requester[10] = {8,9,10,0xff,0xfe,11,12,13,0,3};
    uint8_t get[80]={13,2}, out[P4_PTP_MANAGEMENT_REPLY_MAX];
    p4_ptp_put16(get+2,54);
    memcpy(get+20,requester,10);
    memcpy(get+34,local.identity,8);
    p4_ptp_put16(get+42,1);
    get[44]=3;get[45]=2;
    p4_ptp_put16(get+30,65535);
    p4_ptp_put16(get+48,1);
    p4_ptp_put16(get+50,2);
    p4_ptp_put16(get+52,0x2000);
    assert(p4_ptp_management_reply(get,54,&c,&local,P4_PTP_PORT_MASTER,37,0x3c,true,out)==74);
    assert(out[0]==13 && out[1]==2 && out[6]==4 && out[32]==4 && out[33]==0x7f &&
           p4_ptp_get16(out+2)==74 && p4_ptp_get16(out+30)==65535);
    assert(!memcmp(out+34,requester,10) && out[44]==1 && out[45]==1 && out[46]==2);
    assert(p4_ptp_get16(out+48)==1 && p4_ptp_get16(out+50)==22 &&
           p4_ptp_get16(out+52)==0x2000 && p4_ptp_get16(out+56)==1);
    assert(out[58]==128 && out[59]==248 && out[60]==0x29 && !memcmp(out+64,local.identity,8));
    p4_ptp_put16(get+52,0x2003);
    assert(p4_ptp_management_reply(get,54,&c,&local,P4_PTP_PORT_MASTER,37,0x3c,true,out)==58);
    assert(p4_ptp_get16(out+54)==37 && out[56]==0x3c && out[57]==0x20);
    assert(p4_ptp_management_reply(get,54,&c,&local,P4_PTP_PORT_PASSIVE,37,0x3c,true,out)==58);
    assert(p4_ptp_get16(out+54)==0 && out[56]==0 && out[57]==0xa0);
    p4_ptp_put16(get+52,0x2004);
    p4_ptp_put16(get+2,80); p4_ptp_put16(get+50,28); /* Zero-filled GET with a reserved dataset. */
    assert(p4_ptp_management_reply(get,80,&c,&local,P4_PTP_PORT_LISTENING,0,0,false,out)==80);
    assert(out[64]==4 && out[75]==3 && (int8_t)out[76]==-3 && out[77]==1 && out[79]==2);
    get[79]=1;
    assert(!p4_ptp_management_reply(get,80,&c,&local,P4_PTP_PORT_LISTENING,0,0,false,out));
    get[79]=0;
    get[46]=1; /* SET is ignored even on a supported ID. */
    assert(!p4_ptp_management_reply(get,80,&c,&local,P4_PTP_PORT_MASTER,37,0x3c,true,out));
    get[46]=0;get[34]^=1;
    assert(!p4_ptp_management_reply(get,80,&c,&local,P4_PTP_PORT_MASTER,37,0x3c,true,out));
    get[34]^=1;
    get[45]=4;
    assert(!p4_ptp_management_reply(get,80,&c,&local,P4_PTP_PORT_MASTER,37,0x3c,true,out));
    get[45]=2;
    p4_ptp_put16(get+2,54); p4_ptp_put16(get+50,2); p4_ptp_put16(get+52,0xc001);
    assert(p4_ptp_management_reply(get,54,&c,&local,P4_PTP_PORT_MASTER,37,0x3c,true,out)==60);
    assert(p4_ptp_get16(out+48)==2 && p4_ptp_get16(out+50)==8 &&
           p4_ptp_get16(out+52)==6 && p4_ptp_get16(out+54)==0xc001);
    get[1]=0x12;
    p4_ptp_put16(get+52,0x2004);
    assert(p4_ptp_management_reply(get,54,&c,&local,P4_PTP_PORT_MASTER,37,0x3c,true,out)==80);
    assert(out[1]==0x02 && out[32]==4 && out[79]==0x02);
    c.minor_version=1;
    assert(p4_ptp_management_reply(get,54,&c,&local,P4_PTP_PORT_MASTER,37,0x3c,true,out)==80);
    assert(out[1]==0x12 && out[32]==0 && out[79]==0x02);
    get[5]=1;
    assert(!p4_ptp_management_reply(get,54,&c,&local,P4_PTP_PORT_MASTER,37,0x3c,true,out));
}

static void states(void) {
    assert(p4_ptp_select(false,false,false,false,false,false,false,0,0,1000,0,300)==ACQUIRING);
    assert(p4_ptp_select(true,true,false,true,false,false,false,37,50,1000,0,300)==REACQUIRING);
    assert(p4_ptp_select(true,true,false,true,true,true,false,37,50,1000,0,300)==DEGRADED);
    assert(p4_ptp_select(true,true,false,true,true,false,false,0,50,1000,0,300)==DEGRADED);
    assert(p4_ptp_select(true,true,false,true,true,false,false,37,50,1000,0,300)==GNSS_LOCKED);
    assert(p4_ptp_select(true,true,false,true,true,false,false,37,1001,1000,0,300)==DEGRADED);
    assert(p4_ptp_select(true,false,true,true,true,false,false,37,50,1000,1000,300)==HOLDOVER);
    assert(p4_ptp_select(true,false,true,true,true,false,false,37,1001,1000,1000,300)==DEGRADED);
    assert(p4_ptp_select(true,false,true,true,true,false,false,37,50,1000,300*P4_PTP_NS,300)==DEGRADED);
    assert(p4_ptp_select(true,false,true,false,true,false,false,37,50,1000,1000,300)==ACQUIRING);
    /* Exercise the real uncertainty model at both ends of a PPS interval. */
    const uint32_t limit_ns = 1000000;
    const ntp_uncertainty_t early = ntp_pps_uncertainty(0, 1200, 32, 0, 40, 59, 0);
    const ntp_uncertainty_t late = ntp_pps_uncertainty(900000000, 1200, 32, 0, 40, 59, 0);
    const ntp_uncertainty_t ready = ntp_pps_uncertainty(900000000, 1200, 32, 0, 40, 60, 0);
    assert(early.total_ns < limit_ns && late.total_ns > limit_ns && ready.total_ns < limit_ns);
    assert(p4_ptp_select(true,true,false,false,true,false,early.frequency_warming_up,37,
        early.total_ns,limit_ns,0,300)==ACQUIRING);
    assert(p4_ptp_select(true,true,false,false,true,false,late.frequency_warming_up,37,
        late.total_ns,limit_ns,0,300)==ACQUIRING);
    assert(p4_ptp_select(true,true,false,true,true,false,early.frequency_warming_up,37,
        early.total_ns,limit_ns,0,300)==REACQUIRING);
    assert(p4_ptp_select(true,true,false,false,true,false,ready.frequency_warming_up,37,
        ready.total_ns,limit_ns,0,300)==GNSS_LOCKED);
    assert(p4_ptp_accuracy(GNSS_LOCKED,500)==0x29 && p4_ptp_accuracy(HOLDOVER,500)==0xfe);
}

static void event_models(void) {
    p4_ptp_timeline_t timeline = {0};
    p4_clock_view_t view = {.now_ns=P4_PTP_NS,.generation=7,.utc_rate=1,
        .sample.time={.valid=true,.quality=SNTP_QUALITY_PPS,.unix_sec=1796400000}};
    const uint64_t first = view.now_ns;
    p4_ptp_publish_model(&timeline,&view,37);
    view.now_ns += 20000000;
    view.utc_rate = 1.0005;
    p4_ptp_publish_model(&timeline,&view,37);
    const p4_clock_view_t *older = p4_ptp_event_model(&timeline,&view,view.now_ns-1,37);
    assert(older && older->now_ns==first && older->utc_rate==1);
    const p4_clock_view_t *boundary = p4_ptp_event_model(&timeline,&view,view.now_ns,37);
    assert(boundary && boundary->utc_rate==1.0005);
    p4_ptp_publish_model(&timeline,&view,37);
    assert(timeline.count==2);
    for (unsigned i=0;i<P4_PTP_MODELS;++i) {
        view.now_ns += 20000000;
        p4_ptp_publish_model(&timeline,&view,37);
    }
    assert(timeline.count==P4_PTP_MODELS && !p4_ptp_event_model(&timeline,&view,first,37));
    ++view.generation;
    assert(!p4_ptp_event_model(&timeline,&view,view.now_ns,37));
    ++view.now_ns;
    p4_ptp_publish_model(&timeline,&view,37);
    assert(timeline.count==1 && !p4_ptp_event_model(&timeline,&view,view.now_ns-1,37));
    uint64_t queued_event = view.now_ns + 5000000;
    ++view.phase_generation; /* Same UTC source and generation, new phase anchor. */
    view.now_ns += 20000000;
    assert(!p4_ptp_event_model(&timeline, &view, queued_event, 37));
    p4_ptp_publish_model(&timeline, &view, 37);
    assert(timeline.count == 1 && !p4_ptp_event_model(&timeline, &view, queued_event, 37));
    assert(p4_ptp_event_model(&timeline, &view, view.now_ns, 37));
    view.sample.time.quality=SNTP_QUALITY_RTC_SQW;
    assert(!p4_ptp_event_model(&timeline,&view,view.now_ns,37));
    ++view.now_ns;
    p4_ptp_publish_model(&timeline,&view,37);
    assert(!p4_ptp_event_model(&timeline,&view,view.now_ns,38));
    ++view.now_ns;
    p4_ptp_publish_model(&timeline,&view,38);
    assert(timeline.count==1 && !p4_ptp_event_model(&timeline,&view,view.now_ns-1,38));
    view.sample.time.valid=false;
    p4_ptp_publish_model(&timeline,&view,38);
    assert(!timeline.count);
}

int main(void) {
    assert(p4_ptp_anchor_step(0, 120, true) == 25);
    assert(p4_ptp_anchor_step(100, 120, true) == 120);
    assert(p4_ptp_anchor_step(120, 0, false) == 95);
    assert(p4_ptp_anchor_step(25, 501, true) == 0);
    assert(p4_ptp_anchor_step(0, -120, true) == -25);
    utc_tai();
    leap_metadata();
    frames_and_bmca();
    receive_profile();
    management();
    states();
    event_models();
    puts("P4 PTP time, wire format, election, rollover, and holdover tests passed");
    return 0;
}
