#include "p4_update.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>

static void u32(uint8_t *p,uint32_t n) { for(unsigned i=0;i<4;++i)p[i]=(uint8_t)(n>>(8*i)); }
int main(void) {
    uint8_t image[P4_UPDATE_PREFIX_SIZE]={0};
    image[0]=0xe9;image[1]=4;image[12]=0x12;image[23]=1;image[15]=44;image[16]=1;
    u32(image+28,288);u32(image+32,0xabcd5432);memcpy(image+80,"pico_time_p4",13);
    memcpy(image+288,"PICO_TIME_P4_OTA",16);u32(image+304,1);u32(image+308,1);u32(image+312,1);
    assert(!p4_update_check(image,sizeof(image),1024,P4_UPDATE_SLOT_SIZE,1,302));
    assert(p4_update_check(image,sizeof(image),1024,P4_UPDATE_SLOT_SIZE,0,302));
    assert(p4_update_check(image,sizeof(image),1024,P4_UPDATE_SLOT_SIZE,1,103));
    assert(p4_update_check(NULL,sizeof(image),1024,P4_UPDATE_SLOT_SIZE,1,302));
    assert(p4_update_check(image,319,1024,P4_UPDATE_SLOT_SIZE,1,302));
    assert(p4_update_check(image,sizeof(image),P4_UPDATE_SLOT_SIZE+1,P4_UPDATE_SLOT_SIZE,1,302));
    assert(p4_update_check(image,sizeof(image),320,P4_UPDATE_SLOT_SIZE,1,302));
    const unsigned positions[]={0,1,12,23,32,80,92,288,304,308,312,316};
    for(unsigned i=0;i<sizeof(positions)/sizeof(positions[0]);++i) {
        uint8_t copy[sizeof(image)];memcpy(copy,image,sizeof(image));copy[positions[i]]^=0x80;
        assert(p4_update_check(copy,sizeof(copy),1024,P4_UPDATE_SLOT_SIZE,1,302));
    }
    image[17]=0x2d;image[18]=1; /* maximum revision 301 */
    assert(p4_update_check(image,sizeof(image),1024,P4_UPDATE_SLOT_SIZE,1,302));
    char key[65];memset(key,'a',64);key[64]=0;
    assert(p4_update_key_matches(key,key,64));
    assert(!p4_update_key_matches(key,key,63));
    char wrong[65];memcpy(wrong,key,sizeof(key));wrong[63]='b';
    assert(!p4_update_key_matches(key,wrong,64));
    assert(!p4_update_key_matches(key,NULL,64));
    puts("P4 update identity: chip, silicon, receiver, layout, size, prefix and key validation passed");
}
