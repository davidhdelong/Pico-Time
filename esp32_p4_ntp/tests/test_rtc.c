#include "p4_clock.h"
#include "board.h"
#include <assert.h>
#include <math.h>
#include <stdio.h>
#include <string.h>
#define NS 1000000000ULL
static const int64_t BASE=1795000000;
typedef struct { uint8_t regs[19]; bool fail,drop_calendar; unsigned osf_clear_writes; } fake_t;
static bool read_fake(void *ctx,uint8_t reg,uint8_t *out,size_t n) {
    fake_t *f=ctx;if (f->fail || reg+n>19) return false;memcpy(out,f->regs+reg,n);return true;
}
static bool write_fake(void *ctx,uint8_t reg,const uint8_t *data,size_t n) {
    fake_t *f=ctx;if (f->fail || reg+n>19) return false;
    if (reg==0 && f->drop_calendar) return true;
    for (size_t i=0;i<n;++i) {
        if (reg+i==15) {
            if (!(data[i]&0x80)) ++f->osf_clear_writes;
            f->regs[15]=(f->regs[15]&data[i]&0x83)|(f->regs[15]&4)|(data[i]&8);
        } else f->regs[reg+i]=data[i];
    }
    return true;
}
static void update(p4_clock_t *c,unsigned n) {
    p4_rtc_registers_t r={.epoch_s=BASE+n,.control=0x40,.status=8,.aging=-8,.temperature=23.75,.calendar_valid=true};
    p4_rtc_update(&c->rtc,&r,true,(uint64_t)n*NS+200000000);
}
static void edge(p4_clock_t *c,unsigned n) {
    uint64_t ns=(uint64_t)n*NS+300000000;
    p4_sample_t s=p4_clock_sample(c,ns);
    p4_rtc_edge(&c->rtc,ns,true,s.locked,c->trusted_ns,c->trusted_epoch_s,c->period_ns,c->samples,s.uncertainty.total_ns);
    p4_rtc_edge(&c->rtc,ns+500000000,false,false,0,0,0,0,0);
}
static void train(p4_clock_t *c,unsigned first,unsigned last) {
    for (unsigned n=first;n<=last;++n) {
        p4_clock_pps(c,(uint64_t)n*NS);assert(p4_clock_utc(c,BASE+n,(uint64_t)n*NS+100000000));
        update(c,n);edge(c,n);
    }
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
    assert(p4_rtc_configure(&bus));assert(f.regs[14]==0x40);assert(f.regs[15]==0x8b);assert(f.regs[16]==248);
    assert(p4_rtc_read(&bus,&r));assert(r.aging==-8&&r.temperature==-0.75&&(r.status&0x80));
    f.drop_calendar=true;assert(!p4_rtc_set_calendar(&bus,BASE+100));assert(f.osf_clear_writes==0);assert(f.regs[15]&0x80);
    f.drop_calendar=false;assert(p4_rtc_set_calendar(&bus,BASE+100));assert(f.osf_clear_writes==1);assert(f.regs[15]==0xb);assert(f.regs[16]==248);
    f.fail=true;assert(!p4_rtc_read(&bus,&r));assert(!p4_rtc_set_calendar(&bus,BASE));assert(!p4_rtc_configure(&bus));
}
static void holdover_and_faults(void) {
    p4_clock_t c;p4_clock_init(&c,1000);c.rtc.capture_bound_ns=2000;train(&c,1,120);
    assert(p4_rtc_qualified(&c.rtc,120800000000ULL));assert(c.rtc.aging==-8);
    uint64_t ref=c.rtc.reference_ns;
    for (unsigned n=121;n<=130;++n) {update(&c,n);edge(&c,n);}
    p4_sample_t s=p4_clock_sample(&c,130900000000ULL);
    assert(!s.locked&&s.time.quality==SNTP_QUALITY_RTC_SQW);assert(s.time.unix_sec==BASE+130);
    assert(c.rtc.reference_ns==ref&&c.holdover.active);assert(s.uncertainty.total_ns<100000000);
    uint8_t req[48]={0x23},reply[48];req[40]=42;
    assert(p4_ntp_reply(&c,req,48,130910000000ULL,130911000000ULL,reply));
    assert(reply[1]==2&&(reply[0]>>6)==0&&!memcmp(reply+12,"RTC ",4)&&reply[24]==42);
    train(&c,131,140);assert(p4_clock_sample(&c,140900000000ULL).locked);
    p4_rtc_registers_t bad={.control=0x40,.status=0x88,.calendar_valid=true};
    p4_rtc_update(&c.rtc,&bad,true,141000000000ULL);assert(!c.rtc.calendar_valid&&!c.rtc.phase.qualified);
    assert(!p4_rtc_qualified(&c.rtc,141000000000ULL));
    p4_clock_init(&c,1000);train(&c,1,120);
    p4_rtc_update(&c.rtc,NULL,false,121000000000ULL);assert(!c.rtc.present&&c.rtc.i2c_errors==1);
    assert(!p4_rtc_qualified(&c.rtc,121000000000ULL));
    p4_clock_init(&c,1000);train(&c,1,120);update(&c,124);
    s=p4_clock_sample(&c,124400000000ULL);assert(s.time.quality!=SNTP_QUALITY_RTC_SQW&&!c.rtc.phase.qualified);
    assert(p4_ntp_reply(&c,req,48,124410000000ULL,124411000000ULL,reply));assert(reply[1]==16&&(reply[0]>>6)==3);
    p4_clock_init(&c,1000);train(&c,1,120);
    for (unsigned n=121;n<=21000;++n) {update(&c,n);edge(&c,n);(void)p4_clock_sample(&c,(uint64_t)n*NS+900000000);}
    s=p4_clock_sample(&c,21000900000000ULL);assert(s.time.quality==SNTP_QUALITY_COARSE_RTC);
    assert(p4_ntp_reply(&c,req,48,21000910000000ULL,21000911000000ULL,reply));assert(reply[1]==16&&(reply[0]>>6)==3);
    p4_clock_init(&c,1000);train(&c,1,120);
    for (unsigned n=121;n<=123;++n) {
        p4_clock_pps(&c,(uint64_t)n*NS);assert(p4_clock_utc(&c,BASE+n,(uint64_t)n*NS+100000000));
        update(&c,n);
        p4_rtc_edge(&c.rtc,(uint64_t)n*NS+310000000,true,true,c.trusted_ns,c.trusted_epoch_s,c.period_ns,c.samples,100000);
    }
    assert(!c.rtc.phase.qualified); /* Three outliers invalidate the learned map. */
    p4_clock_init(&c,1000);train(&c,1,120);
    assert(p4_clock_utc(&c,BASE+120+86400,120101000000ULL));assert(!c.rtc.phase.qualified);
}
/* A +10 ppm RTC must not accumulate its raw drift into served holdover UTC. */
static void learned_frequency_holdover(void) {
    p4_clock_t c;p4_clock_init(&c,1000);
    for (unsigned n=1;n<=1500;++n) {
        if (n<=900) {
            p4_clock_pps(&c,(uint64_t)n*NS);
            assert(p4_clock_utc(&c,BASE+n,(uint64_t)n*NS+100000000));
        }
        update(&c,n);
        uint64_t edge_ns=(uint64_t)n*NS+300000000-(uint64_t)n*10000;
        p4_sample_t gps=p4_clock_sample(&c,edge_ns);
        p4_rtc_edge(&c.rtc,edge_ns,true,gps.locked,c.trusted_ns,c.trusted_epoch_s,c.period_ns,c.samples,gps.uncertainty.total_ns);
        p4_rtc_edge(&c.rtc,edge_ns+500000000,false,false,0,0,0,0,0);
        p4_sample_t sample=p4_clock_sample(&c,edge_ns+600000000);
        if (n==1500) {
            assert(c.rtc.frequency.valid && c.rtc.frequency.frequency_error_ppm>9.9 && c.rtc.frequency.frequency_error_ppm<10.1);
            assert(sample.time.quality==SNTP_QUALITY_RTC_SQW);
            double utc=(double)(sample.time.unix_sec-BASE)+(double)sample.time.fraction/4294967296.0;
            double actual=(double)(edge_ns+600000000)/1e9;
            assert(fabs(utc-actual)<0.002);
            assert(sample.uncertainty.total_ns>=2000000);
        }
    }
}
static void cold_boot_and_signal(void) {
    p4_clock_t c;p4_clock_init(&c,1000);update(&c,1);
    p4_sample_t s=p4_clock_sample(&c,1500000000ULL);assert(s.time.valid&&s.time.quality==SNTP_QUALITY_COARSE_RTC);
    uint8_t req[48]={0x23},p[48];assert(p4_ntp_reply(&c,req,48,1510000000ULL,1511000000ULL,p));assert(p[1]==16&&(p[0]>>6)==3);
    for (unsigned n=1;n<=270;++n) rtc_32k_observe(&c.rtc.signal,(uint64_t)n*NS,n,true,1000000000);
    assert(c.rtc.signal.valid&&c.rtc.signal.samples==4);
    (void)p4_clock_sample(&c,274000000000ULL);assert(!c.rtc.signal.valid);
    rtc_32k_observe(&c.rtc.signal,275000000000ULL,271,true,1000000000);assert(!c.rtc.signal.valid);
}
int main(void) {
    codec_and_verified_bus();holdover_and_faults();learned_frequency_holdover();cold_boot_and_signal();
    puts("P4 RTC: Gregorian/BCD/12h, OSF-safe verified writes, retained trim, qualification, RTC NTP, loss/recovery, expiry, missing RTC and 32 kHz passed");
}
