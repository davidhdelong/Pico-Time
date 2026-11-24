/* Loopback-only protocol fixture: host clock timestamps simulate the hardware
 * handoff. This tests chrony interoperability, not P4 hardware accuracy. */
#define _POSIX_C_SOURCE 200809L
#include "p4_interleave.h"
#include <arpa/inet.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>
static volatile sig_atomic_t running=1;
static void stop(int n){(void)n;running=0;}
static uint64_t mono(void){struct timespec t;clock_gettime(CLOCK_MONOTONIC,&t);return (uint64_t)t.tv_sec*1000000000ULL+(uint64_t)t.tv_nsec;}
static p4_clock_view_t current(void){
    struct timespec t;uint64_t now=mono();clock_gettime(CLOCK_REALTIME,&t);
    p4_clock_view_t v={.now_ns=now,.utc_rate=1,.reference_s=t.tv_sec-1,.generation=1};
    v.sample.time.valid=true;v.sample.time.quality=SNTP_QUALITY_PPS;v.sample.time.unix_sec=t.tv_sec;
    v.sample.time.fraction=(uint32_t)(((uint64_t)t.tv_nsec<<32)/1000000000ULL);v.sample.uncertainty.total_ns=100000;
    return v;
}
int main(void){
    signal(SIGTERM,stop);signal(SIGINT,stop);
    int fd=socket(AF_INET,SOCK_DGRAM,0);struct sockaddr_in local={.sin_family=AF_INET,.sin_addr.s_addr=htonl(INADDR_LOOPBACK)};
    if(fd<0||bind(fd,(struct sockaddr *)&local,sizeof(local)))return 1;
    socklen_t len=sizeof(local);if(getsockname(fd,(struct sockaddr *)&local,&len))return 2;
    struct timeval timeout={.tv_usec=100000};setsockopt(fd,SOL_SOCKET,SO_RCVTIMEO,&timeout,sizeof(timeout));
    printf("PORT %u\n",(unsigned)ntohs(local.sin_port));fflush(stdout);
    p4_interleave_t state={0};
    while(running){
        uint8_t request[513],reply[48];struct sockaddr_in peer;socklen_t size=sizeof(peer);
        int n=recvfrom(fd,request,sizeof(request),0,(struct sockaddr *)&peer,&size);uint64_t rx=mono();
        if(n<0)continue;
        p4_clock_view_t v=current();p4_interleave_ticket_t ticket;
        if(!p4_interleave_prepare(&state,peer.sin_addr.s_addr,request,(size_t)n,&v,rx,1000,true,reply,&ticket))continue;
        bool sent=sendto(fd,reply,sizeof(reply),0,(struct sockaddr *)&peer,size)==sizeof(reply);uint64_t tx=mono();
        v=current();p4_interleave_finish(&state,&ticket,&v,sent,true,tx,1000);
    }
    printf("basic=%u interleaved=%u\n",(unsigned)state.basic,(unsigned)state.interleaved);close(fd);return 0;
}
