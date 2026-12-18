#include "gnss.h"
#include "p4_clock.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>
static void sentence(const char *body,char out[192]) {
    unsigned sum=0;for(const char *p=body;*p;++p)sum^=(unsigned char)*p;
    snprintf(out,192,"$%s*%02X",body,sum);
}
static void train(p4_clock_t *c,unsigned start,unsigned end,unsigned latency) {
    for(unsigned i=start;i<=end;++i) {
        uint64_t edge=(uint64_t)i*1000000000ULL;
        p4_clock_pps(c,edge);
        assert(p4_clock_utc(c,1795000000+i,edge+latency));
    }
}
int main(void) {
    p4_clock_t c;p4_clock_init(&c,1000);
    train(&c,1,40,180000000); /* A legitimate delay above the residual limit. */
    assert(c.association_samples==40 && c.association_latency_ns==180000000);
    assert(c.association_window_ns==25000000);
    uint64_t last=c.message_ns;uint32_t samples=c.association_samples;
    assert(!p4_clock_utc(&c,1795000040,40000000000ULL+400000000));
    assert(c.message_ns==last && c.association_samples==samples && c.association_rejected==1);
    assert(p4_clock_utc(&c,1795000040,40000000000ULL+181000000)); /* duplicate never retrains */
    assert(c.association_samples==samples);
    assert(!p4_clock_utc(&c,1795000040,40900000000ULL));
    for(unsigned i=41;i<=44;++i)p4_clock_pps(&c,(uint64_t)i*1000000000ULL);
    assert(p4_clock_utc(&c,1795000044,44400000000ULL)); /* UTC loss relearns changed delay */
    assert(c.association_samples==1 && c.association_latency_ns==400000000);
    train(&c,45,60,400000000);
    p4_clock_pps(&c,63000000000ULL); /* PPS interruption also relearns */
    assert(c.association_samples==0);
    assert(p4_clock_utc(&c,1795000063,63050000000ULL));
    assert(c.association_latency_ns==50000000);
    p4_clock_fault(&c);assert(c.association_samples==0 && !c.epoch_known);

    p4_clock_init(&c,1200);
    train(&c,1,120,48000000);
    const uint32_t accepted = c.samples;
    for (unsigned i=121;i<=125;++i) {
        uint64_t edge=(uint64_t)i*1000000000ULL+(i==121?60000:0);
        assert(p4_clock_pps(&c,edge)==(i!=121));
        if (i==121) assert(c.trusted_raw_ns==120000000000ULL);
        assert(c.recovery.locked && c.samples>=accepted);
        bool accepted_label=p4_clock_utc(&c,1795000000+i,edge+85000000);
        assert(accepted_label==(i!=121));
        assert(c.frequency_period_ns==1000000000u);
        if (i<=122) assert(c.samples==accepted);
    }
    assert(c.association_latency_ns==85000000 && c.rejected==1);
    /* A persistent displacement fails the two-period continuity check. */
    assert(!p4_clock_pps(&c,126000060000ULL));
    assert(!p4_clock_pps(&c,127000060000ULL));
    assert(!c.recovery.locked && c.samples==0);
    p4_gnss_diagnostics_t d={0};ubx_frame_t f={.cls=1,.id=0x35,.len=32};
    f.payload[5]=2;f.payload[8]=0;f.payload[16]=8;f.payload[20]=2;f.payload[28]=8;
    assert(p4_gnss_diagnostics_ubx(&d,&f,1000000000));
    assert(d.satellite_valid && d.satellites.total==2 && d.satellites.used==2);
    assert(d.satellites.gps_used==1 && d.satellites.galileo_used==1);
    f.len=31;assert(!p4_gnss_diagnostics_ubx(&d,&f,2000000000));
    assert(d.nav_sat_messages==1 && d.satellite_ns==1000000000);
    ubx_frame_t sec={.cls=0x27,.id=0x09,.len=12,.payload={1,0,0,0,5}};
    assert(p4_gnss_diagnostics_ubx(&d,&sec,1000000000));
    assert(d.jamming_enabled && d.jamming_state==2 && d.sec_sig_ns==1000000000);
    sec.len=8;sec.payload[0]=2;sec.payload[1]=3;sec.payload[3]=1;
    assert(p4_gnss_diagnostics_ubx(&d,&sec,2000000000));
    assert(d.jamming_enabled && d.jamming_state==1);
    sec.payload[3]=2;
    assert(!p4_gnss_diagnostics_ubx(&d,&sec,3000000000));
    assert(d.sec_sig_ns==2000000000 && d.jamming_state==1);
    sec.payload[0]=3;sec.payload[3]=1;sec.payload[1]=7;
    assert(p4_gnss_diagnostics_ubx(&d,&sec,3000000000));
    assert(d.jamming_enabled && d.jamming_state==3);
    f=(ubx_frame_t){.cls=0x0d,.id=1,.len=16};
    memset(f.payload+8,0xff,4);f.payload[12]=4;f.payload[14]=3;
    assert(p4_gnss_diagnostics_ubx(&d,&f,2000000000));
    assert(d.pulse_valid && d.pulse.q_err==-1 && d.pulse.week==4 && d.pulse.flags==3);
    f.len=15;assert(!p4_gnss_diagnostics_ubx(&d,&f,3000000000));
    assert(d.tim_tp_messages==1);
    f=(ubx_frame_t){.cls=1,.id=4,.len=18,
        .payload={[6]=156,[8]=85,[10]=42,[11]=1,[12]=98}};
    assert(p4_gnss_diagnostics_ubx(&d,&f,2500000000ULL));
    assert(d.nav_dop_ns==2500000000ULL && d.nav_dop.pdop_100==156 &&
        d.nav_dop.tdop_100==85 && d.nav_dop.vdop_100==298 && d.nav_dop.hdop_100==98);
    f.len=17;
    assert(!p4_gnss_diagnostics_ubx(&d,&f,3000000000ULL) && d.nav_dop_ns==2500000000ULL);
    char line[192];
    sentence("GPGSA,A,3,04,05,,09,12,,,,,,,,1.8,1.0,1.5",line);
    assert(p4_gnss_diagnostics_nmea(&d,line,3000000000));
    assert(d.dop_valid && d.hdop_valid && d.pdop==1.8 && d.hdop==1 && d.vdop==1.5);
    line[strlen(line)-1]='z';assert(!p4_gnss_diagnostics_nmea(&d,line,4000000000));
    assert(d.gsa_messages==1);
    sentence("GPGSA,A,1,,,,,,,,,,,,,99.9,99.9,99.9",line);
    assert(p4_gnss_diagnostics_nmea(&d,line,4000000000));assert(!d.dop_valid);
    ubx_nav_sat_summary_t satellites;
    sentence("GPGSV,2,2,05,05,30,100,42",line);
    assert(!p4_gnss_diagnostics_nmea(&d,line,5000000000));
    assert(!p4_gnss_gsv_summary(&d,5000000000,&satellites));
    sentence("GPGSV,2,1,05,01,30,100,42,02,30,100,42,03,30,100,42,04,30,100,42",line);
    assert(p4_gnss_diagnostics_nmea(&d,line,5000000000));
    assert(!p4_gnss_gsv_summary(&d,5000000000,&satellites));
    sentence("GPGSV,2,2,05,05,30,100,42",line);
    assert(p4_gnss_diagnostics_nmea(&d,line,5100000000));
    assert(p4_gnss_gsv_summary(&d,5200000000,&satellites) && satellites.total==5);
    sentence("GNGSV,1,1,02,01,30,100,42,02,30,100,42",line);
    assert(p4_gnss_diagnostics_nmea(&d,line,5300000000));
    assert(p4_gnss_gsv_summary(&d,5400000000,&satellites) && satellites.total==2); /* no mixed double count */
    assert(!p4_gnss_gsv_summary(&d,16000000000ULL,&satellites));
    memset(&d,0,sizeof(d));
    sentence("GPGSV,2,1,05,01,30,100,42,02,30,100,42,03,30,100,42,04,30,100,42",line);
    assert(p4_gnss_diagnostics_nmea(&d,line,20000000000ULL));
    sentence("GPGSV,2,2,05,05,30,100,42",line);
    assert(!p4_gnss_diagnostics_nmea(&d,line,24000000000ULL));
    assert(!p4_gnss_gsv_summary(&d,24000000000ULL,&satellites));
    puts("P4 diagnostics: metadata bounds, GSA/GSV sequencing/staleness, UART residual rejection and interruption relearning passed");
}
