#include "p4_net_time.h"
#include <math.h>
#include <string.h>

static uint16_t be16(const uint8_t *p){return (uint16_t)((uint16_t)p[0]<<8|p[1]);}
static void put16(uint8_t *p,uint16_t v){p[0]=(uint8_t)(v>>8);p[1]=(uint8_t)v;}
static uint32_t sum16(const uint8_t *p,size_t n,uint32_t sum){
    while(n>=2){sum+=be16(p);p+=2;n-=2;}if(n)sum+=(uint32_t)p[0]<<8;
    return sum;
}
static uint16_t fold(uint32_t sum){while(sum>>16)sum=(sum&65535u)+(sum>>16);return (uint16_t)~sum;}
bool p4_net_parse(const uint8_t *f,size_t n,const uint8_t mac[6],const uint8_t ip[4],p4_net_request_t *r){
    if(!f||!r||!mac||!ip||!ip[0]||n<14+20+8+48||memcmp(f,mac,6)||be16(f+12)!=0x0800)return false;
    const uint8_t *p=f+14;size_t ihl=(p[0]&15u)*4u,total=be16(p+2);
    if((p[0]>>4)!=4||ihl!=20||total<ihl+8+48||total>n-14||
       (be16(p+6)&0xbfffu)||!p[8]||p[9]!=17||memcmp(p+16,ip,4)||fold(sum16(p,ihl,0)))return false;
    if(!p[12]||p[12]==127||p[12]>=224||!memcmp(p+12,"\xff\xff\xff\xff",4))return false;
    const uint8_t *u=p+ihl;size_t size=be16(u+4);
    if(!be16(u)||be16(u+2)!=123||size!=total-ihl||size<8+48||size>8+P4_NET_PAYLOAD_MAX)return false;
    if(be16(u+6)&&fold(sum16(u,size,sum16(p+12,8,17+(uint32_t)size))))return false;
    if((u[8]&7u)!=3||((u[8]>>3)&7u)<3||((u[8]>>3)&7u)>4)return false;
    memset(r,0,sizeof(*r));memcpy(r->peer_mac,f+6,6);memcpy(r->local_mac,f,6);
    memcpy(r->peer_ip,p+12,4);memcpy(r->local_ip,p+16,4);
    r->peer_port=be16(u);r->length=(uint16_t)(size-8);memcpy(r->payload,u+8,r->length);return true;
}
size_t p4_net_response(const p4_net_request_t *r,const uint8_t payload[48],uint16_t id,uint8_t f[P4_NET_FRAME_MAX]){
    memset(f,0,P4_NET_FRAME_MAX);memcpy(f,r->peer_mac,6);memcpy(f+6,r->local_mac,6);put16(f+12,0x0800);
    uint8_t *p=f+14; p[0]=0x45;put16(p+2,76);put16(p+4,id);put16(p+6,0x4000);p[8]=64;p[9]=17;
    memcpy(p+12,r->local_ip,4);memcpy(p+16,r->peer_ip,4);put16(p+10,fold(sum16(p,20,0)));
    uint8_t *u=p+20;put16(u,123);put16(u+2,r->peer_port);put16(u+4,56);memcpy(u+8,payload,48);
    uint16_t ck=fold(sum16(u,56,sum16(p+12,8,17+56)));put16(u+6,ck?ck:65535);return P4_NET_FRAME_MAX;
}
bool p4_clock_map_observe(p4_clock_map_t *m,uint64_t mac,uint64_t before,uint64_t after){
    if(!mac||after<before||after-before>20000)return false;
    p4_cross_stamp_t p={mac,before+(after-before)/2,(after-before+1)/2+250};
    if(!m->have){m->a=m->b=p;m->have=true;m->valid=false;return false;}
    if(p.mac_ns<=m->b.mac_ns||p.system_ns<=m->b.system_ns){m->a=m->b=p;m->valid=false;return false;}
    if(p.system_ns-m->b.system_ns<100000000ULL)return m->valid;
    m->a=m->b;m->b=p;
    uint64_t span=m->b.mac_ns-m->a.mac_ns;
    m->rate=(double)(m->b.system_ns-m->a.system_ns)/(double)span;
    m->valid=span<=2000000000ULL&&isfinite(m->rate)&&m->rate>=0.9995&&m->rate<=1.0005;
    return m->valid;
}
bool p4_clock_map_convert(const p4_clock_map_t *m,uint64_t mac,uint64_t now,uint64_t *system,uint64_t *bound){
    if(!m->valid||now<m->b.system_ns||now-m->b.system_ns>1000000000ULL)return false;
    bool forward=mac>=m->b.mac_ns;uint64_t delta=forward?mac-m->b.mac_ns:m->b.mac_ns-mac;
    if(delta>1000000000ULL)return false;
    uint64_t offset=(uint64_t)((double)delta*m->rate);
    if((forward&&UINT64_MAX-m->b.system_ns<offset)||(!forward&&offset>m->b.system_ns))return false;
    uint64_t value=forward?m->b.system_ns+offset:m->b.system_ns-offset;
    double uncertainty=(double)(m->a.bound_ns+m->b.bound_ns)/(double)(m->b.mac_ns-m->a.mac_ns);
    if(uncertainty<1e-6)uncertainty=1e-6;
    uint64_t error=m->b.bound_ns+(uint64_t)ceil(delta*uncertainty)+250;
    if(error>50000||(value>now&&value-now>error))return false;
    *system=value;*bound=error;return true;
}
