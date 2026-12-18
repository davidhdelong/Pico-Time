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
/* Fit offsets relative to the newest sample, avoiding precision loss from
 * subtracting large double timestamps. All samples retain their read brackets. */
static void map_fit(p4_clock_map_t *m) {
    double sx=0,sy=0,sxx=0,sxy=0;
    for(unsigned i=0;i<m->count;++i) {
        const p4_cross_stamp_t *p=&m->history[i];
        double x=-(double)(m->b.mac_ns-p->mac_ns);
        double y=-(double)(m->b.system_ns-p->system_ns);
        sx+=x;sy+=y;sxx+=x*x;sxy+=x*y;
    }
    m->mean_x=sx/m->count;m->sxx=sxx-sx*m->mean_x;
    m->rate=m->sxx>0 ? (sxy-sx*sy/m->count)/m->sxx : 0;
    m->intercept_ns=(sy-m->rate*sx)/m->count;
    m->valid=m->count>=2 && isfinite(m->rate) && m->rate>=0.9995 && m->rate<=1.0005;
    m->residual_ns=0;
    if(m->valid)for(unsigned i=0;i<m->count;++i) {
        const p4_cross_stamp_t *p=&m->history[i];
        double x=-(double)(m->b.mac_ns-p->mac_ns);
        double y=-(double)(m->b.system_ns-p->system_ns);
        double residual=fabs(y-(m->intercept_ns+m->rate*x));
        if(residual>m->residual_ns)m->residual_ns=residual;
    }
}
static void map_restart(p4_clock_map_t *m,p4_cross_stamp_t p) {
    m->count=1;m->next=1;m->outliers=0;m->have=true;m->valid=false;
    m->a=m->b=p;m->history[0]=p;m->intercept_ns=0;m->residual_ns=0;
    ++m->resets;
}
bool p4_mac_read_pair_valid(uint64_t first, uint64_t next, uint64_t bracket, uint32_t increment) {
    /* Bound the elapsed counter advance with room for quantization and the
     * local timer's 100 ns increments. Both readings belong to one bracket. */
    uint64_t tolerance = increment > 250 ? increment : 250;
    return first && next >= first && bracket <= P4_MAC_BRACKET_MAX_NS &&
           increment <= P4_MAC_BRACKET_MAX_NS && next-first <= bracket + tolerance * 2;
}
bool p4_clock_map_observe(p4_clock_map_t *m,uint64_t mac,uint64_t before,uint64_t after){
    if(!mac||after<before||after-before>P4_MAC_BRACKET_MAX_NS)return false;
    p4_cross_stamp_t p={mac,before+(after-before)/2,(after-before+1)/2+P4_MAC_BRACKET_ALLOWANCE_NS};
    if(!m->have){map_restart(m,p);return false;}
    if(p.mac_ns<=m->b.mac_ns||p.system_ns<=m->b.system_ns ||
       p.system_ns-m->b.system_ns>2000000000ULL) {map_restart(m,p);return false;}
    if(p.system_ns-m->b.system_ns<100000000ULL)return m->valid;
    /* A narrow but biased read must not steer the fitted clock. Three
     * successive outliers restart acquisition so a real clock change recovers. */
    if(m->valid && m->count>=4) {
        double predicted=m->intercept_ns+m->rate*(double)(p.mac_ns-m->b.mac_ns);
        double residual=fabs((double)(p.system_ns-m->b.system_ns)-predicted);
        if(residual>1000.0+3.0*(p.bound_ns+m->b.bound_ns+m->residual_ns)) {
            ++m->rejected;
            if(++m->outliers>=3)map_restart(m,p);
            return false;
        }
    }
    m->outliers=0;m->a=m->b;m->b=p;
    m->history[m->next]=p;m->next=(m->next+1)%P4_MAP_SAMPLES;
    if(m->count<P4_MAP_SAMPLES)++m->count;
    map_fit(m);return m->valid;
}
p4_map_result_t p4_clock_map_convert_event(const p4_clock_map_t *m,uint64_t mac,uint64_t now,
                                           uint64_t *system,uint64_t *bound){
    if(!m->valid||m->outliers||now<m->b.system_ns||now-m->b.system_ns>1000000000ULL)return P4_MAP_UNAVAILABLE;
    double x=mac>=m->b.mac_ns?(double)(mac-m->b.mac_ns):-(double)(m->b.mac_ns-mac);
    if(fabs(x)>1e9)return P4_MAP_UNAVAILABLE;
    double offset=m->intercept_ns+x*m->rate;
    if(!isfinite(offset)||fabs(offset)>2e9)return P4_MAP_UNAVAILABLE;
    uint64_t magnitude=(uint64_t)llround(fabs(offset));
    if((offset>=0 && UINT64_MAX-m->b.system_ns<magnitude)||
       (offset<0 && magnitude>m->b.system_ns))return P4_MAP_UNAVAILABLE;
    uint64_t value=offset>=0?m->b.system_ns+magnitude:m->b.system_ns-magnitude;
    /* L1 propagation of each bracket through the OLS prediction weights,
     * plus measured nonlinearity and a 1 ppm extrapolation allowance. */
    double error=250+m->residual_ns+fabs(x)*1e-6;
    for(unsigned i=0;i<m->count;++i) {
        double xi=-(double)(m->b.mac_ns-m->history[i].mac_ns);
        double weight=1.0/m->count+(x-m->mean_x)*(xi-m->mean_x)/m->sxx;
        error+=fabs(weight)*m->history[i].bound_ns;
    }
    if(!isfinite(error)||error>50000)return P4_MAP_UNAVAILABLE;
    uint64_t allowance=(uint64_t)ceil(error);
    if(value>now && value-now>allowance)return P4_MAP_FUTURE;
    *system=value;*bound=allowance;return P4_MAP_OK;
}
bool p4_clock_map_convert(const p4_clock_map_t *m,uint64_t mac,uint64_t now,uint64_t *system,uint64_t *bound){
    return p4_clock_map_convert_event(m,mac,now,system,bound)==P4_MAP_OK;
}
