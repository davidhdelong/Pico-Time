#pragma once
#include "p4_clock.h"
#define P4_INTERLEAVE_PAIRS 64u
#define P4_INTERLEAVE_MAX_AGE_NS 3600000000000ULL
typedef struct {
    uint64_t rx,tx,mono_ns,error_ns;
    uint32_t address;
    bool valid;
} p4_interleave_pair_t;
typedef struct {
    p4_interleave_pair_t pairs[P4_INTERLEAVE_PAIRS];
    uint32_t generation,basic,interleaved;
    sntp_quality_t quality;
    unsigned next;
} p4_interleave_t;
typedef struct {
    uint64_t rx,rx_mono;
    uint32_t address,generation;
    sntp_quality_t quality;
    bool save,interleaved;
} p4_interleave_ticket_t;
bool p4_interleave_prepare(p4_interleave_t *state,uint32_t address,const uint8_t *request,size_t length,
                          const p4_clock_view_t *clock,uint64_t rx_ns,uint64_t map_error,bool hardware_rx,
                          uint8_t response[48],p4_interleave_ticket_t *ticket);
void p4_interleave_finish(p4_interleave_t *state,const p4_interleave_ticket_t *ticket,
                         const p4_clock_view_t *clock,bool sent,bool hardware_tx,uint64_t tx_ns,uint64_t map_error);
