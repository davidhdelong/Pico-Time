#!/usr/bin/env python3
"""Exercise the firmware's actual two-step TX and E2E reply with fake EMAC I/O."""
from pathlib import Path
import subprocess
import tempfile

project = Path(__file__).resolve().parents[1]
source = (project / "main/p4_ptp.c").read_text()
stamp_types = source[source.index("typedef enum {\n    STAMP_OK"):source.index("typedef struct {\n    unsigned sync")]
adapter = source[source.index("static uint64_t transmit("):source.index("static void clock_quality(")]
prelude = stamp_types + r'''
#include <assert.h>
#include <math.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>
#include "p4_ptp_core.h"
#include "p4_net_time.h"
#define SOC_EMAC_IEEE1588V2_SUPPORTED 1
#define ESP_OK 0
#define TS_FUTURE_NS 50000
#define PHY_ALLOWANCE_NS 10000
typedef int esp_err_t;
typedef struct { uint32_t seconds,nanoseconds; } eth_mac_time_t;
typedef struct {p4_clock_view_t view; bool calendar_conflict;} p4_ptp_reference_t;
typedef struct {unsigned sync,follow,delay_resp,hw_tx,hw_rx,missing,association,tx_errors; unsigned rx_rejected[STAMP_RESULT_COUNT],tx_rejected[STAMP_RESULT_COUNT];uint64_t tx_wait_max_ns,rx_processing_max_ns;} stats_t;
typedef struct {p4_ptp_reference_t ref; int offset, anchor_applied_ns; stats_t stats;} public_t;
typedef struct {uint64_t mac_ns;} packet_t;
static p4_ptp_reference_t reference;
static bool network_valid = true, driver_error, map_failed;
static uint64_t tx_stamp = 12000000500ULL, monotonic = 1000000000;
static uint8_t last_frame[P4_PTP_FRAME];
static uint8_t wire_version;
static unsigned general_tx, event_tx;
static unsigned p4_hwntp_timestamp_resolution_ns(void) { return 10; }
static uint64_t now(void) { return monotonic; }
static p4_ptp_reference_t ref(void) { return reference; }
static struct {uint8_t local[6],id[8];int eth;uint64_t (*now)(void);p4_ptp_reference_t (*reference)(void);}
ptp = {.local={2,0,1,2,3,4},.eth=1,.now=now,.reference=ref};
static bool active(uint32_t net,uint32_t cfg) { return network_valid && net==1 && cfg==2; }
static uint64_t emac_ns(const eth_mac_time_t *t) { return (uint64_t)t->seconds * P4_PTP_NS + t->nanoseconds; }
p4_map_result_t p4_clock_map_convert_event(const p4_clock_map_t *m, uint64_t mac,uint64_t now_ns,uint64_t *system,uint64_t *bound) {
    (void)m;
    if(map_failed || mac < 11000000000ULL) return P4_MAP_UNAVAILABLE;
    *system=mac-11000000000ULL;*bound=500;
    return *system > now_ns && *system-now_ns > *bound ? P4_MAP_FUTURE : P4_MAP_OK;
}
static int esp_eth_transmit_ctrl_vargs(int eth,void *ts,unsigned argc,...) {
    assert(eth==1 && argc==2);
    va_list v;va_start(v,argc);const uint8_t *frame=va_arg(v,const uint8_t *);
    uint32_t len=va_arg(v,uint32_t);va_end(v);
    assert(len==60 && frame[12]==0x88 && frame[13]==0xf7);
    const struct ptp_sync_s *sync=(const void *)(frame+14);
    assert(sync->header.messagetype==0 && sync->header.flags[0]==2);
    assert(sync->header.version==wire_version && sync->header.controlfield==0);
    assert(p4_ptp_get16(sync->header.sequenceid)==65535);
    ++event_tx;
    *(eth_mac_time_t *)ts=(eth_mac_time_t){tx_stamp/P4_PTP_NS,tx_stamp%P4_PTP_NS};
    return driver_error ? -1 : ESP_OK;
}
static int esp_eth_transmit(int eth,const void *frame,uint32_t len) {
    assert(eth==1 && len<=sizeof(last_frame));
    memcpy(last_frame,frame,len);++general_tx;return ESP_OK;
}
'''
cases = r'''
int main(int argc, char **argv) {
    assert(argc==2 && (argv[1][0]=='0' || argv[1][0]=='1'));
    p4_ptp_config_t cfg=p4_ptp_defaults();
    cfg.minor_version=argv[1][0]-'0';
    wire_version=cfg.minor_version ? 0x12 : 0x02;
    p4_ptp_leap_t leap={0};
    cfg.utc_offset=37;cfg.utc_valid_until=2000000000;
    p4_ptp_identity(ptp.local,ptp.id);
    p4_clock_map_t map={0};
    public_t p={.offset=37,.anchor_applied_ns=75};
    p4_ptp_timeline_t timeline={0};
    p.ref.view=(p4_clock_view_t){.now_ns=monotonic,.generation=3,.utc_rate=1,
        .sample.time={.valid=true,.quality=SNTP_QUALITY_PPS,.unix_sec=1796400000}};
    p4_ptp_publish_model(&timeline,&p.ref.view,37);
    reference=p.ref;
    reference.view.now_ns=monotonic+20000;
    reference.view.utc_rate=1.0005; /* An update while Sync was in flight. */
    sync_frame(&p,&cfg,&leap,&map,&timeline,65535,1,2);
    assert(event_tx==1 && general_tx==1 && p.stats.sync==1 && p.stats.follow==1 && p.stats.hw_tx==1);
    struct ptp_follow_up_s follow;
    memcpy(&follow,last_frame+14,sizeof(follow));
    assert(p4_ptp_get16(follow.header.sequenceid)==65535 && follow.header.messagetype==8);
    assert(follow.header.version==wire_version && follow.header.controlfield==(cfg.minor_version ? 0 : 2));
    uint8_t expected[10];p4_ptp_encode_stamp(expected,(p4_ptp_stamp_t){1796400037,575});
    assert(memcmp(expected,follow.origintimestamp,10)==0);

    tx_stamp=0;sync_frame(&p,&cfg,&leap,&map,&timeline,65535,1,2);
    assert(event_tx==2 && general_tx==1 && p.stats.missing==1 && p.stats.sync==2);
    tx_stamp=11900000000ULL;sync_frame(&p,&cfg,&leap,&map,&timeline,65535,1,2);
    assert(p.stats.association==1 && general_tx==1);
    tx_stamp=12000000500ULL;reference.view.generation=4;
    sync_frame(&p,&cfg,&leap,&map,&timeline,65535,1,2);
    assert(p.stats.association==2 && general_tx==1);
    driver_error=true;sync_frame(&p,&cfg,&leap,&map,&timeline,65535,1,2);
    assert(p.stats.tx_errors==1 && general_tx==1);
    network_valid=false;sync_frame(&p,&cfg,&leap,&map,&timeline,65535,1,2);
    assert(event_tx==5 && general_tx==1);

    reference.view.generation=3;
    network_valid=true;
    uint8_t frame[14+sizeof(struct ptp_delay_req_s)]={0};
    memcpy(frame,p4_ptp_multicast,6);
    frame[6]=0x04;
    p4_ptp_put16(frame+12,P4_PTP_ETHERTYPE);
    struct ptp_delay_req_s delay={0};
    p4_ptp_header(&delay.header,PTP_MSGTYPE_DELAY_REQ,sizeof(delay),&cfg,ptp.id,13);
    delay.header.sourceidentity[0]=0xde;
    delay.header.sourceportindex[1]=2;
    delay.header.correction[4]=0xa5;
    memcpy(frame+14,&delay,sizeof(delay));
    struct ptp_header_s request;
    assert(p4_ptp_parse(frame,sizeof(frame),ptp.local,cfg.domain,&request));
    packet_t packet={.mac_ns=12000010000ULL};
    /* This packet arrived 10 us after the batch snapshot, beyond the 500 ns
     * map allowance. A model published later must not re-date it either. */
    p4_clock_view_t newer=p.ref.view;
    newer.now_ns=monotonic+15000;
    newer.utc_rate=1.0005;
    newer.sample.time.fraction=85899; /* about 20 us: visibly different from the old projection */
    p4_ptp_publish_model(&timeline,&newer,37);
    delay_frame(&p,&cfg,&leap,&map,&timeline,&packet,&request,1,2);
    p4_ptp_encode_stamp(expected,(p4_ptp_stamp_t){1796400037,10075});
    assert(general_tx==2 && p.stats.hw_rx==1 && p.stats.delay_resp==1);
    struct ptp_delay_resp_s response;
    memcpy(&response,last_frame+14,sizeof(response));
    assert(response.header.messagetype==9 && p4_ptp_get16(response.header.sequenceid)==13);
    assert(response.header.version==wire_version && response.header.controlfield==(cfg.minor_version ? 0 : 3));
    assert(response.reqidentity[0]==0xde && response.reqportindex[1]==2 && response.header.correction[4]==0xa5);
    assert(memcmp(expected,response.receivetimestamp,10)==0);
    cfg.max_error_ns=10505; /* 500 ns map + 75 ns anchor + 10 us PHY + 10 ns SDK tick. */
    delay_frame(&p,&cfg,&leap,&map,&timeline,&packet,&request,1,2);
    assert(general_tx==2 && p.stats.association==3);
    cfg.max_error_ns=1000000;
    map_failed=true;delay_frame(&p,&cfg,&leap,&map,&timeline,&packet,&request,1,2);
    packet.mac_ns=0;delay_frame(&p,&cfg,&leap,&map,&timeline,&packet,&request,1,2);
    assert(general_tx==2 && p.stats.association==4 && p.stats.missing==2);
    assert(p.stats.tx_rejected[STAMP_TX_WINDOW]==1 && p.stats.tx_rejected[STAMP_MODEL]==1);
    assert(p.stats.rx_rejected[STAMP_BUDGET]==1 && p.stats.rx_rejected[STAMP_MAP]==1);
    map_failed=false;
    packet.mac_ns=12000050000ULL; /* after even the fresh processing snapshot */
    delay_frame(&p,&cfg,&leap,&map,&timeline,&packet,&request,1,2);
    assert(p.stats.rx_rejected[STAMP_FUTURE]==1 && general_tx==2);
    reference.view.generation=4;
    packet.mac_ns=12000010000ULL; /* queued in the old generation */
    delay_frame(&p,&cfg,&leap,&map,&timeline,&packet,&request,1,2);
    assert(p.stats.rx_rejected[STAMP_MODEL]==1 && general_tx==2);
    uint8_t management[P4_PTP_MANAGEMENT_REPLY_MAX]={P4_PTP_MANAGEMENT,2};
    const uint8_t peer_mac[6]={0x02,9,8,7,6,5};
    assert(transmit(management,sizeof(management),peer_mac,false,&p.stats));
    assert(general_tx==3 && !memcmp(last_frame,peer_mac,6) &&
           last_frame[12]==0x88 && last_frame[13]==0xf7 && last_frame[14]==P4_PTP_MANAGEMENT);
    puts("P4 PTP actual packet adapter: same-descriptor hardware TX, failed/stale TX rejection, E2E RX and correction passed");
}
'''
with tempfile.TemporaryDirectory(prefix="p4-ptp-test-") as temp:
    file = Path(temp) / "test.c"
    file.write_text(prelude + adapter + cases)
    for flags in ([], ["-fsanitize=address,undefined", "-fno-sanitize-recover=all"]):
        exe = Path(temp) / "test"
        subprocess.run(["cc", "-std=c11", "-Wall", "-Wextra", "-Werror", *flags,
                        "-I" + str(project / "main"), str(file),
                        str(project / "main/p4_ptp_core.c"), str(project.parent / "ntp_uncertainty.c"), str(project.parent / "rtc_holdover.c"),
                        "-lm", "-o", str(exe)], check=True)
        for minor in ("0", "1"):
            subprocess.run([str(exe), minor], check=True)
