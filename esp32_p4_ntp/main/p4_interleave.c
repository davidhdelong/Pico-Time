#include "p4_interleave.h"
#include <string.h>

static uint64_t get64(const uint8_t *p){uint64_t x=0;for(unsigned i=0;i<8;++i)x=x<<8|p[i];return x;}
static void put64(uint8_t *p,uint64_t x){for(unsigned i=0;i<8;++i)p[7-i]=(uint8_t)(x>>(8*i));}
static void sync_clock(p4_interleave_t *s,const p4_clock_view_t *v){
    if(s->generation!=v->generation||s->quality!=v->sample.time.quality){
        memset(s->pairs,0,sizeof(s->pairs));s->generation=v->generation;s->quality=v->sample.time.quality;
    }
    for(unsigned i=0;i<P4_INTERLEAVE_PAIRS;++i){
        p4_interleave_pair_t *p=&s->pairs[i];
        if(p->valid&&(v->now_ns<p->mono_ns||v->now_ns-p->mono_ns>P4_INTERLEAVE_MAX_AGE_NS))p->valid=false;
    }
}
static bool collision(const p4_interleave_t *s,uint64_t stamp,bool receive){
    for(unsigned i=0;i<P4_INTERLEAVE_PAIRS;++i)
        if(s->pairs[i].valid&&(receive?s->pairs[i].rx:s->pairs[i].tx)==stamp)return true;
    return false;
}
bool p4_interleave_prepare(p4_interleave_t *s,uint32_t address,const uint8_t *req,size_t length,
                          const p4_clock_view_t *v,uint64_t rx_ns,uint64_t map_error,bool hw,
                          uint8_t out[48],p4_interleave_ticket_t *t){
    if(!req||length<48||length>512||(req[0]&7)!=3||((req[0]>>3)&7)<3||((req[0]>>3)&7)>4)return false;
    sync_clock(s,v);memset(t,0,sizeof(*t));memset(out,0,48);
    bool dated=v->sample.time.valid,qualified=dated&&timing_stratum(v->sample.time.quality)<16;
    uint64_t rx=0,tx=0;
    if(dated&&(!p4_clock_stamp(v,rx_ns,&rx)||!p4_clock_stamp(v,v->now_ns,&tx)))return false;
    /* Type bits below the P4 clock's precision keep receive/transmit cookies
     * disjoint. Resolve repeated clock values without moving by a timer tick. */
    if(dated){rx&=~1ULL;if(!rx)rx=2;while(collision(s,rx,true))rx+=2;tx|=1ULL;while(collision(s,tx,false))tx+=2;}
    uint64_t error=ntp_saturating_add(v->sample.uncertainty.total_ns,map_error);
    uint64_t origin=get64(req+40);
    bool v4=((req[0]>>3)&7)==4;
    if(hw&&qualified&&v4&&get64(req+32)!=get64(req+40)&&get64(req+24)){
        for(unsigned i=0;i<P4_INTERLEAVE_PAIRS;++i){
            p4_interleave_pair_t *p=&s->pairs[i];
            if(p->valid&&p->address==address&&p->rx==get64(req+24)){
                origin=get64(req+32);tx=p->tx;t->interleaved=true;
                if(error<p->error_ns)error=p->error_ns;
                p->valid=false;break; /* RFC 9769: consume each receive cookie once. */
            }
        }
    }
    put64(out+24,origin);put64(out+32,rx);put64(out+40,tx);
    if(qualified)ntp_write_u32(out+16,(uint32_t)(v->reference_s+2208988800LL));
    ntp_response_header(out,v->sample.time.quality,v->sample.time.quality,qualified,qualified,0,error,error);
    out[0]=(uint8_t)((out[0]&0xc7u)|(req[0]&0x38u)); /* Match v3/v4 basic clients. */
    *t=(p4_interleave_ticket_t){rx,rx_ns,address,v->generation,v->sample.time.quality,hw&&qualified&&v4,t->interleaved};
    return true;
}
void p4_interleave_finish(p4_interleave_t *s,const p4_interleave_ticket_t *t,
                         const p4_clock_view_t *v,bool sent,bool hw,uint64_t tx_ns,uint64_t error){
    if(!sent)return;
    if(t->interleaved)++s->interleaved;else ++s->basic;
    sync_clock(s,v);
    if(!t->save||!hw||v->generation!=t->generation||v->sample.time.quality!=t->quality||tx_ns<t->rx_mono)return;
    uint64_t tx;if(!p4_clock_stamp(v,tx_ns,&tx))return;
    tx|=1ULL;while(collision(s,tx,false))tx+=2;
    p4_interleave_pair_t *p=&s->pairs[s->next];s->next=(s->next+1)%P4_INTERLEAVE_PAIRS;
    *p=(p4_interleave_pair_t){t->rx,tx,v->now_ns,ntp_saturating_add(v->sample.uncertainty.total_ns,error),t->address,true};
}
