#include "p4_net_time.h"
#include "p4_interleave.h"
#include <assert.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void put64(uint8_t *p,uint64_t x){for(unsigned i=0;i<8;++i)p[7-i]=(uint8_t)(x>>(8*i));}
static uint64_t get64(const uint8_t *p){uint64_t x=0;for(unsigned i=0;i<8;++i)x=x<<8|p[i];return x;}
static p4_clock_view_t view(uint64_t now){
    p4_clock_view_t v={.now_ns=now,.utc_rate=1.0,.reference_s=1795000000,.generation=1};
    v.sample.time.valid=true;v.sample.time.quality=SNTP_QUALITY_PPS;v.sample.time.unix_sec=1795000000+(int64_t)(now/1000000000ULL);
    v.sample.time.fraction=(uint32_t)(((now%1000000000ULL)<<32)/1000000000ULL);v.sample.uncertainty.total_ns=1000;return v;
}
static void test_frames(void){
    p4_net_request_t source={.peer_mac={2,1,2,3,4,5},.local_mac={2,6,7,8,9,10},
        .peer_ip={10,1,2,3},.local_ip={10,1,2,4},.peer_port=123};
    uint8_t frame[P4_NET_FRAME_MAX],packet[48]={0x23};packet[40]=1;
    size_t n=p4_net_response(&source,packet,123,frame);assert(n==90);
    p4_net_request_t parsed;
    assert(p4_net_parse(frame,n,source.peer_mac,source.peer_ip,&parsed));
    assert(parsed.peer_port==123&&parsed.length==48&&!memcmp(parsed.payload,packet,48));
    assert(!memcmp(parsed.peer_ip,source.local_ip,4)&&!memcmp(parsed.local_ip,source.peer_ip,4));
    for(size_t len=0;len<n;++len)assert(!p4_net_parse(frame,len,source.peer_mac,source.peer_ip,&parsed));
    const unsigned bad[]={0,12,14,16,20,22,23,24,30,36,38,40,50,89};
    for(unsigned i=0;i<sizeof(bad)/sizeof(bad[0]);++i){
        uint8_t copy[sizeof(frame)];memcpy(copy,frame,sizeof(copy));copy[bad[i]]^=1;
        assert(!p4_net_parse(copy,sizeof(copy),source.peer_mac,source.peer_ip,&parsed));
    }
    frame[40]=frame[41]=0; /* UDP's optional IPv4 checksum. */
    assert(p4_net_parse(frame,n,source.peer_mac,source.peer_ip,&parsed));
    uint8_t random[700];
    for(unsigned i=0;i<20000;++i){
        size_t size=(size_t)rand()%sizeof(random);for(size_t j=0;j<size;++j)random[j]=(uint8_t)rand();
        (void)p4_net_parse(random,size,source.peer_mac,source.peer_ip,&parsed);
    }
}
static void test_map(void){
    p4_clock_map_t m={0};uint64_t system,bound;
    assert(!p4_clock_map_observe(&m,1000000000,9999999000,10000001000));
    assert(p4_clock_map_observe(&m,1500000000,10500009000,10500011000));
    assert(p4_clock_map_convert(&m,1600000000,10600020000,&system,&bound));
    assert(system>=10600011999&&system<=10600012001&&bound>=1250);
    assert(p4_clock_map_convert_event(&m,1600000000,10600000000,&system,&bound)==P4_MAP_FUTURE);
    assert(!p4_clock_map_convert(&m,1600000000,12000000000,&system,&bound));
    assert(!p4_clock_map_convert(&m,2600000000,10500010000,&system,&bound));
    assert(!p4_clock_map_observe(&m,1700000000,10700000000,10700100000)); /* Wide bracket ignored. */
    assert(!p4_clock_map_observe(&m,1,10800000000,10800001000)&&!m.valid); /* MAC reset. */
    assert(!p4_clock_map_observe(&m,500000001,12000000000,12000001000)&&!m.valid); /* Bad clock ratio. */
}
static void test_regression(void) {
    p4_clock_map_t m={0};double old_square=0,new_square=0;unsigned measured=0;
    uint64_t previous_mac=0,previous_system=0,system,bound;
    const uint64_t base=100000000000000ULL;
    for(unsigned i=0;i<800;++i) {
        uint64_t mac=base+(uint64_t)i*250000000;
        uint64_t truth=10*base+(uint64_t)i*250005000;
        int jitter=(int)((i*73u)%401)-200;
        uint64_t midpoint=(uint64_t)((int64_t)truth+jitter);
        (void)p4_clock_map_observe(&m,mac,midpoint-500,midpoint+500);
        if(i>40) {
            uint64_t event=mac+100000000,now=truth+100010000;
            assert(p4_clock_map_convert(&m,event,now,&system,&bound));
            uint64_t expected=truth+100002000;
            double enew=(double)((int64_t)system-(int64_t)expected);
            double old=(double)((int64_t)midpoint-(int64_t)expected)+
                1e8*(double)(midpoint-previous_system)/(double)(mac-previous_mac);
            assert(fabs(enew)<=bound);new_square+=enew*enew;old_square+=old*old;++measured;
        }
        previous_mac=mac;previous_system=midpoint;
    }
    assert(new_square<old_square*0.5 && m.count==P4_MAP_SAMPLES);
    printf("MAC clock synthetic jitter: two-point RMSE %.2f ns, fitted %.2f ns\n",
        sqrt(old_square/measured),sqrt(new_square/measured));
    /* A narrow but bad sample is rejected without moving the model; a real
     * step forces reacquisition after three consecutive outliers. */
    uint64_t mac=m.b.mac_ns+250000000,mid=m.b.system_ns+250005000;
    assert(!p4_clock_map_observe(&m,mac,mid+20000,mid+21000));
    assert(m.valid && m.rejected==1);
    assert(!p4_clock_map_convert(&m,mac,mid+30000,&system,&bound));
    for(unsigned i=1;i<=2;++i)
        assert(!p4_clock_map_observe(&m,mac+i*250000000,mid+i*250005000+20000,mid+i*250005000+21000));
    assert(!m.valid && m.count==1 && m.rejected==3);
    assert(p4_clock_map_observe(&m,mac+750000000,mid+750015000+20000,mid+750015000+21000));
    assert(!p4_clock_map_convert(&m,mac,mid+3000000000ULL,&system,&bound));
}
static void test_protocol(void){
    p4_interleave_t state={0};uint8_t req[48]={0x23},out[48];p4_interleave_ticket_t t;
    p4_clock_view_t v=view(10000000000ULL);put64(req+40,0x1234);
    assert(p4_interleave_prepare(&state,1,req,48,&v,v.now_ns-10000,300,true,out,&t));
    uint64_t rx1=get64(out+32);assert(get64(out+24)==0x1234&&!t.interleaved&&(get64(out+40)&1)&&!(rx1&1));
    p4_clock_view_t after=view(v.now_ns+20000);
    p4_interleave_finish(&state,&t,&after,true,true,v.now_ns+10000,300);assert(state.basic==1);
    uint64_t tx1=state.pairs[0].tx;
    v=view(11000000000ULL);put64(req+24,rx1);put64(req+32,0x8888);put64(req+40,0x9999);
    assert(p4_interleave_prepare(&state,1,req,48,&v,v.now_ns-10000,300,true,out,&t));
    assert(t.interleaved&&get64(out+24)==0x8888&&get64(out+40)==tx1);
    assert(out[1]==1&&(out[0]&7)==4&&!memcmp(out+12,"GPS ",4));
    assert(p4_interleave_prepare(&state,1,req,48,&v,v.now_ns-10000,300,true,out,&t)&&!t.interleaved); /* Once only. */
    /* A fresh pair, then same request from another IP must remain basic. */
    p4_interleave_finish(&state,&t,&v,true,true,v.now_ns,300);uint64_t rx2=t.rx;
    put64(req+24,rx2);v=view(12000000000ULL);
    assert(p4_interleave_prepare(&state,2,req,48,&v,v.now_ns,300,true,out,&t)&&!t.interleaved);
    put64(req+32,get64(req+40));
    assert(p4_interleave_prepare(&state,1,req,48,&v,v.now_ns,300,true,out,&t)&&!t.interleaved);
    put64(req+32,0x8888);
    assert(p4_interleave_prepare(&state,1,req,48,&v,v.now_ns,300,false,out,&t)&&!t.interleaved&&!t.save);
    req[0]=0x1b;assert(p4_interleave_prepare(&state,1,req,48,&v,v.now_ns,300,true,out,&t)&&!t.interleaved&&!t.save);assert(((out[0]>>3)&7)==3);req[0]=0x23;
    ++v.generation;
    assert(p4_interleave_prepare(&state,1,req,48,&v,v.now_ns,300,true,out,&t)&&!t.interleaved);
    p4_interleave_finish(&state,&t,&v,false,true,v.now_ns,300);
    for(unsigned i=0;i<P4_INTERLEAVE_PAIRS;++i)assert(!state.pairs[i].valid);
    p4_interleave_finish(&state,&t,&v,true,false,v.now_ns,300);
    for(unsigned i=0;i<P4_INTERLEAVE_PAIRS;++i)assert(!state.pairs[i].valid);
    p4_interleave_finish(&state,&t,&v,true,true,v.now_ns,300);
    put64(req+24,t.rx);v.now_ns+=P4_INTERLEAVE_MAX_AGE_NS+1;
    assert(p4_interleave_prepare(&state,1,req,48,&v,v.now_ns,300,true,out,&t)&&!t.interleaved);
    v=view(13000000000ULL);v.sample.time.quality=SNTP_QUALITY_COARSE_RTC;
    assert(p4_interleave_prepare(&state,1,req,48,&v,v.now_ns,300,true,out,&t)&&!t.save&&out[1]==16);
    v.sample.time.valid=false;
    assert(p4_interleave_prepare(&state,1,req,48,&v,v.now_ns,300,true,out,&t)&&!get64(out+32)&&!get64(out+40));
    req[0]=0x24;assert(!p4_interleave_prepare(&state,1,req,48,&v,v.now_ns,300,true,out,&t));
    /* Repeated clock values get distinct cookies; bounded state evicts old pairs. */
    memset(&state,0,sizeof(state));memset(req,0,sizeof(req));req[0]=0x23;put64(req+40,7);
    v=view(14000000000ULL);uint64_t first=0,last=0;
    for(unsigned i=0;i<P4_INTERLEAVE_PAIRS+1;++i){
        assert(p4_interleave_prepare(&state,1,req,48,&v,v.now_ns,300,true,out,&t));
        if(!i)first=t.rx;else assert(t.rx!=last);
        last=t.rx;p4_interleave_finish(&state,&t,&v,true,true,v.now_ns,300);
    }
    put64(req+24,first);put64(req+32,123);put64(req+40,456);
    assert(p4_interleave_prepare(&state,1,req,48,&v,v.now_ns,300,true,out,&t)&&!t.interleaved);
    /* Snapshot conversion across a second / NTP era never changes the view. */
    v=view(20000000000ULL);v.sample.time.unix_sec=2200000000LL;uint64_t stamp;
    assert(p4_clock_stamp(&v,v.now_ns-1000000,&stamp));
    uint64_t base=(uint64_t)(uint32_t)(2200000000LL+2208988800LL)<<32;
    assert(stamp<base&&base-stamp>4294966&&base-stamp<4294969);
    assert(!p4_clock_stamp(&v,v.now_ns-300000000,&stamp));
    assert(!p4_clock_stamp(&v,v.now_ns+100000,&stamp));
}
int main(void){
    assert(p4_mac_read_pair_valid(1999999990ULL,2000000020ULL,300,50));
    assert(!p4_mac_read_pair_valid(1000000010ULL,2000000020ULL,300,50));
    assert(!p4_mac_read_pair_valid(2999999990ULL,2000000020ULL,300,50));
    assert(!p4_mac_read_pair_valid(1000000000ULL,1000020100ULL,20001,50));
    assert(p4_mac_read_pair_valid(1000000000ULL,1000000540ULL,100,0));
test_frames();test_map();test_regression();test_protocol();puts("P4 hardware NTP: frame checksums/bounds/fuzz, affine mapping, UTC conversion, interleave cookies, replay/IP/version/failure/expiry/quality and era rollover passed");}
