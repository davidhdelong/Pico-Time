#include "p4_clock.h"
#include "board.h"
#include <assert.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define NS 1000000000ULL
static const int64_t BASE=1795000000;
typedef struct {
    uint8_t regs[19];
    bool fail,drop_calendar,drop_aging,drop_conversion;
    unsigned osf_clear_writes,aging_writes,conversion_requests;
} fake_t;
static bool read_fake(void *ctx,uint8_t reg,uint8_t *out,size_t n) {
    fake_t *f=ctx;if (f->fail || reg+n>19) return false;memcpy(out,f->regs+reg,n);return true;
}
static bool write_fake(void *ctx,uint8_t reg,const uint8_t *data,size_t n) {
    fake_t *f=ctx;if (f->fail || reg+n>19) return false;
    if (reg==0 && f->drop_calendar) return true;
    if (reg==0x10) {
        ++f->aging_writes;
        if (f->drop_aging) return true;
    }
    if (reg==0x0e && (data[0]&0x20)) {
        ++f->conversion_requests;
        if (f->drop_conversion) return true;
    }
    for (size_t i=0;i<n;++i) {
        if (reg+i==15) {
            if (!(data[i]&0x80)) ++f->osf_clear_writes;
            f->regs[15]=(f->regs[15]&data[i]&0x83)|(f->regs[15]&4)|(data[i]&8);
        } else f->regs[reg+i]=data[i];
    }
    return true;
}
static void verified_aging_and_conversion(void) {
    fake_t chip={0};
    p4_rtc_bus_t bus={.ctx=&chip,.read=read_fake,.write=write_fake};
    chip.regs[0x0e]=4;
    chip.regs[0x0f]=8|4|3;
    assert(!p4_rtc_write_aging(&bus,1,-1)); /* Only one step. */
    assert(!p4_rtc_write_aging(&bus,1,0));  /* Stale starting value. */
    assert(chip.aging_writes==0);
    chip.drop_aging=true;
    assert(!p4_rtc_write_aging(&bus,0,-1));
    assert(chip.regs[0x10]==0);
    chip.drop_aging=false;
    assert(p4_rtc_write_aging(&bus,0,-1));
    assert(chip.regs[0x10]==255 && chip.regs[0x0f]==15);
    bool requested=false, complete=false;
    assert(p4_rtc_aging_conversion(&bus,-1,&requested,&complete));
    assert(!requested && !complete && chip.conversion_requests==0);
    chip.regs[0x0f]&=(uint8_t)~4;
    chip.drop_conversion=true;
    assert(!p4_rtc_aging_conversion(&bus,-1,&requested,&complete));
    chip.drop_conversion=false;
    assert(p4_rtc_aging_conversion(&bus,-1,&requested,&complete));
    assert(requested && !complete && chip.regs[0x0e]==0x24);
    assert(p4_rtc_aging_conversion(&bus,-1,&requested,&complete) && !complete);
    chip.regs[0x0e]&=(uint8_t)~0x20;chip.regs[0x0f]|=4;
    assert(p4_rtc_aging_conversion(&bus,-1,&requested,&complete) && !complete);
    chip.regs[0x0f]&=(uint8_t)~4;
    assert(p4_rtc_aging_conversion(&bus,-1,&requested,&complete) && complete);
    assert(chip.conversion_requests==2 && chip.regs[0x0f]==11);
    assert(!p4_rtc_aging_conversion(&bus,0,&requested,&complete));
}
static void codec_and_verified_bus(void) {
    assert(P4_UBX_BAUD==38400);
    for (int64_t epoch=946684800;epoch<4102444800LL;epoch+=86400) {
        uint8_t bytes[7];int64_t read;
        assert(p4_rtc_encode(epoch+12345,bytes));assert(p4_rtc_decode(bytes,&read));assert(read==epoch+12345);
    }
    uint8_t bytes[7]={0,0,0x72,1,0x29,2,0x24};int64_t read;
    assert(p4_rtc_decode(bytes,&read));bytes[2]=0x52;int64_t midnight;
    assert(p4_rtc_decode(bytes,&midnight));assert(read-midnight==43200);
    bytes[4]=0x30;assert(!p4_rtc_decode(bytes,&read));bytes[4]=0x29;bytes[6]=0x23;assert(!p4_rtc_decode(bytes,&read));
    bytes[6]=0x24;bytes[0]=0x6a;assert(!p4_rtc_decode(bytes,&read));
    assert(!p4_rtc_encode(4102444800LL,bytes));
    fake_t f={0};assert(p4_rtc_encode(BASE,f.regs));f.regs[14]=0x9f;f.regs[15]=0x83;f.regs[16]=248;f.regs[17]=0xff;f.regs[18]=0x40;
    p4_rtc_bus_t bus={.ctx=&f,.read=read_fake,.write=write_fake};p4_rtc_registers_t r;
    assert(p4_rtc_configure(&bus));assert(f.regs[14]==0x04);assert(f.regs[15]==0x8b);assert(f.regs[16]==248);
    assert(p4_rtc_read(&bus,&r));assert(r.aging==-8&&r.temperature==-0.75&&(r.status&0x80));
    f.drop_calendar=true;assert(!p4_rtc_set_calendar(&bus,BASE+100));assert(f.osf_clear_writes==0);assert(f.regs[15]&0x80);
    f.drop_calendar=false;assert(p4_rtc_set_calendar(&bus,BASE+100));assert(f.osf_clear_writes==1);assert(f.regs[15]==0xb);assert(f.regs[16]==248);
    f.fail=true;assert(!p4_rtc_read(&bus,&r));assert(!p4_rtc_set_calendar(&bus,BASE));assert(!p4_rtc_configure(&bus));
}
typedef struct {p4_clock_t c;uint64_t next_pps,message;int64_t message_epoch;uint32_t sequence_base;bool delayed_capture;} sim_t;
static void init(sim_t *s) {
    memset(s,0,sizeof(*s));p4_clock_init(&s->c,1000);s->next_pps=NS;
}
static uint64_t report(sim_t *s,unsigned index,bool gps,double offset,double ppm) {
    uint64_t now=(uint64_t)llround(offset*1e9+index*1e9/(1+ppm/1e6));
    uint64_t captured=now,bound=50000;
    if(s->delayed_capture) {
        unsigned lag=(index*31)%129;
        double cycle=1e9/(32768*(1+ppm/1e6));
        uint64_t read=now+(uint64_t)llround((lag+(index%7)/8.0)*cycle);
        assert(p4_rtc_capture_time((int)lag,read-50,read+150,&captured,&bound));
        now=read+1150;
    }
    while(s->next_pps<=now) {
        if(gps && s->message && s->message<=s->next_pps)
            assert(p4_clock_utc(&s->c,s->message_epoch,s->message));
        s->message=0;
        if(gps) {
            p4_clock_pps(&s->c,s->next_pps);
            s->message=s->next_pps+100000000;s->message_epoch=BASE+(int64_t)(s->next_pps/NS);
        }
        s->next_pps+=NS;
    }
    if(gps && s->message && s->message<=now) {
        assert(p4_clock_utc(&s->c,s->message_epoch,s->message));s->message=0;
    }
    if(!gps)s->message=0;
    p4_rtc_registers_t registers={.epoch_s=BASE+(int64_t)(now/NS),.control=4,.status=8,
        .aging=-8,.temperature=23.75,.calendar_valid=true};
    p4_rtc_update(&s->c.rtc,&registers,true,now);
    p4_sample_t sample=p4_clock_sample(&s->c,now);
    p4_rtc_counter(&s->c.rtc,captured,s->sequence_base+index,bound,sample.locked,s->c.trusted_ns,
        s->c.trusted_epoch_s,s->c.frequency_period_ns,s->c.samples,sample.uncertainty.total_ns);
    return now;
}
static void ntp_rtc(p4_clock_t *c,uint64_t now,unsigned stratum) {
    uint8_t request[48]={0x23},reply[48];request[40]=0x55;
    assert(p4_ntp_reply(c,request,48,now,now+1000000,reply));
    assert(reply[1]==stratum && !memcmp(reply+24,request+40,8));
    if(stratum==2)assert(reply[0]>>6==0 && !memcmp(reply+12,"RTC ",4));
    else assert(reply[0]>>6==3);
}
static void qualified_counter_holdover(double offset,double ppm,bool delayed_capture) {
    sim_t s;init(&s);s.delayed_capture=delayed_capture;uint64_t now=0;
    for(unsigned i=1;i<=420;++i) {
        now=report(&s,i,true,offset,ppm);
        if(i<300)assert(!s.c.rtc.epoch_valid);
    }
    assert(s.c.rtc.signal.valid && s.c.rtc.alignment.qualified && s.c.rtc.epoch_valid);
    assert(p4_rtc_qualified(&s.c.rtc,now+1000000));
    assert(fabs(s.c.rtc.signal.frequency_error_ppm-ppm)<(delayed_capture?0.6:0.02));
    uint64_t reference=s.c.rtc.reference_ns;
    for(unsigned i=421;i<=1000;++i)now=report(&s,i,false,offset,ppm);
    p4_sample_t sample=p4_clock_sample(&s.c,now+1000000);
    assert(!sample.locked && sample.time.quality==SNTP_QUALITY_RTC_SQW && s.c.holdover.active);
    int64_t utc=sample.time.unix_sec*(int64_t)NS+(int64_t)(((uint64_t)sample.time.fraction*NS)>>32);
    assert(llabs(utc-(BASE*(int64_t)NS+(int64_t)now+1000000))<1000000);
    assert(s.c.rtc.reference_ns==reference && s.c.rtc.aging==-8);
    ntp_rtc(&s.c,now+2000000,2);
    /* A missing report/IRQ continuity fault cannot silently advance UTC. */
    p4_clock_t gap=s.c;
    p4_rtc_counter(&gap.rtc,now+2*NS,s.sequence_base+1002,50000,false,0,0,1000000000,0,0);
    assert(!gap.rtc.epoch_valid && !gap.rtc.signal.valid && gap.rtc.capture_faults==1);
    ntp_rtc(&gap,now+2*NS+1000000,16);
    p4_clock_t delayed=s.c;
    p4_rtc_counter(&delayed.rtc,now+NS,s.sequence_base+1001,100001,false,0,0,1000000000,0,0);
    assert(!delayed.rtc.epoch_valid && delayed.rtc.capture_faults==1);
    p4_clock_t changed=s.c;
    p4_rtc_counter(&changed.rtc,now+1000250000ULL,s.sequence_base+1001,50000,false,0,0,1000000000,0,0);
    assert(!changed.rtc.epoch_valid && changed.rtc.capture_faults==1);
    p4_clock_t absent=s.c;
    assert(!p4_clock_sample(&absent,now+4*NS).locked && !absent.rtc.epoch_valid);
    ntp_rtc(&absent,now+4*NS+1000000,16);
    p4_clock_t fault=s.c;p4_rtc_update(&fault.rtc,NULL,false,now+NS);
    assert(!fault.rtc.epoch_valid && !fault.rtc.calendar_valid && fault.rtc.i2c_errors==1);
    ntp_rtc(&fault,now+NS+1000000,16);
    p4_rtc_registers_t stopped={.control=4,.status=0x88,.calendar_valid=true};
    fault=s.c;p4_rtc_update(&fault.rtc,&stopped,true,now+NS);
    assert(!fault.rtc.epoch_valid && fault.rtc.osf);
    for(unsigned i=1001;i<=1100;++i)now=report(&s,i,true,offset,ppm);
    assert(p4_clock_sample(&s.c,now+1000000).locked && !s.c.rtc.epoch_valid);
    for(unsigned i=1101;i<=1420;++i)now=report(&s,i,true,offset,ppm);
    assert(s.c.rtc.epoch_valid);
    /* Already-qualified rate cannot evade the common holdover expiry budget. */
    for(unsigned i=1421;i<=25000;++i)now=report(&s,i,false,offset,ppm);
    sample=p4_clock_sample(&s.c,now+1000000);
    assert(sample.time.quality==SNTP_QUALITY_COARSE_RTC);
    ntp_rtc(&s.c,now+2000000,16);
}
static void coarse_without_gps_and_requalification(void) {
    sim_t s;init(&s);uint64_t now=0;
    for(unsigned i=1;i<=400;++i)now=report(&s,i,false,0.25,0);
    assert(!s.c.rtc.epoch_valid && !s.c.rtc.signal.valid);
    ntp_rtc(&s.c,now+1000000,16); /* A battery calendar is not a precision epoch. */
    for(unsigned i=401;i<=820;++i)now=report(&s,i,true,0.25,0);
    assert(s.c.rtc.epoch_valid && s.c.rtc.signal.valid);
    assert(p4_clock_utc(&s.c,s.c.epoch_s+86400,now-now%NS+100000000));
    assert(!s.c.rtc.epoch_valid && !s.c.rtc.signal.valid); /* GNSS epoch discontinuity. */
    init(&s);s.sequence_base=UINT32_MAX-200;
    for(unsigned i=1;i<=420;++i)now=report(&s,i,true,0.25,0);
    assert(s.c.rtc.epoch_valid && s.c.rtc.signal.valid); /* Report sequence wraps safely. */
}
static void long_window_trim_test(double ppm, uint64_t gps_bound, bool ready, int step) {
    p4_rtc_t rtc={0};
    p4_rtc_registers_t registers={.epoch_s=BASE,.control=4,.status=8,.calendar_valid=true};
    p4_rtc_update(&rtc,&registers,true,NS);
    uint64_t now=0;
    for (unsigned i=1;i<=23400;++i) {
        uint64_t physical=(uint64_t)llround(0.23e9+i*1e9/(1.0+ppm/1e6));
        /* Deliberately correlate bounded capture error with time. Residuals
         * alone cannot detect this false slope. */
        now=physical+(uint64_t)i*2;
        uint64_t pps=now/NS*NS;
        p4_rtc_counter(&rtc,now,UINT32_MAX-100u+i,50000,true,pps,BASE+(int64_t)(pps/NS),
                       (uint32_t)NS,100,gps_bound);
        if (i==21500) {
            p4_rtc_trim_status_t early=p4_rtc_trim_status(&rtc,true,now);
            assert(early.estimate_valid && !early.ready && early.candidate_delta==0);
        }
    }
    p4_rtc_trim_status_t s=p4_rtc_trim_status(&rtc,true,now);
    assert(s.samples==RTC_SLOPE_WINDOW && s.fit_span_s>=P4_RTC_TRIM_TEST_WINDOW_S);
    assert(s.estimate_valid && fabs(s.frequency_ppm-ppm)<0.003);
    assert(s.uncertainty_ppm>0.01 && s.ready==ready);
    assert(s.candidate_delta==step);
    assert(rtc.aging==0);
    p4_rtc_update(&rtc,&registers,true,now);
    assert(rtc.signal.valid && p4_rtc_qualified(&rtc,now));
    int8_t target=0;
    assert(!p4_rtc_begin_aging(&rtc,false,now,&target));
    assert(!p4_rtc_begin_aging(&rtc,true,now+3*NS,&target));
    p4_rtc_t applying=rtc;
    assert(p4_rtc_begin_aging(&applying,true,now,&target)==(step!=0));
    if (step) {
        assert(target==step && applying.aging_pending && !p4_rtc_qualified(&applying,now));
        p4_rtc_counter(&applying,now+NS,23401u,50000,true,now,BASE,(uint32_t)NS,100,gps_bound);
        assert(applying.edge_ns==0 && !applying.trim_test.fit.count);
        p4_rtc_t failed=applying;
        p4_rtc_finish_aging(&failed,false);
        assert(failed.aging_failed && !failed.aging_pending && failed.aging_failures==1);
        p4_rtc_t retried=rtc;
        retried.aging_failed=failed.aging_failed;
        assert(!p4_rtc_begin_aging(&retried,true,now,&target));
        p4_rtc_finish_aging(&applying,true);
        assert(applying.aging_adjustments==1 && !applying.aging_pending && !applying.aging_failed);
        assert(!p4_rtc_begin_aging(&applying,true,now,&target));
    }
    p4_rtc_t manually_trimmed=rtc;
    registers.aging=1;
    p4_rtc_update(&manually_trimmed,&registers,true,now);
    assert(!p4_rtc_trim_status(&manually_trimmed,true,now).samples);
    assert(!p4_rtc_trim_status(&rtc,false,now).estimate_valid);
    assert(!p4_rtc_trim_status(&rtc,true,now+3*NS).estimate_valid);
    p4_rtc_counter(&rtc,now+NS,UINT32_MAX-100u+23401u,50000,false,0,0,0,0,0);
    assert(!p4_rtc_trim_status(&rtc,true,now+NS).samples);
    assert(rtc.epoch_valid && rtc.signal.valid); /* Holdover keeps its own model. */
}
int main(void) {
    assert(P4_RTC_32K==2 && P4_RTC_SQW<0);
    codec_and_verified_bus();
    verified_aging_and_conversion();
    qualified_counter_holdover(0.37,10,false);
    qualified_counter_holdover(0.00001,-10,false);
    qualified_counter_holdover(0.37,10,true);
    qualified_counter_holdover(0.37,-10,true);
    coarse_without_gps_and_requalification();
    long_window_trim_test(-0.46,120000,true,-1);
    long_window_trim_test(0.31,120000,true,1);
    long_window_trim_test(0,120000,true,0);
    long_window_trim_test(0.061,1000,true,0);
    long_window_trim_test(-0.46,900000,false,0);
    puts("P4 32k-only RTC: SQW disabled, calendar/trim/OSF safety, GPS epoch alignment, +/-10 ppm rate, arbitrary phase, count wrap/gaps, signal/I2C/OSF faults, NTP holdover/expiry/recovery passed");
}
