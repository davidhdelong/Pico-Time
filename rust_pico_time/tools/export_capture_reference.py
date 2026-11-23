#!/usr/bin/env python3
"""Run the original C DMA-ring poll decision in native host tests only."""
from pathlib import Path
import re
import sys
text=Path(sys.argv[1]).read_text()
function=re.search(r'static void pps_dma_poll\(void\) \{.*?\n\}',text,re.S)
assert function and '#define PPS_DMA_RING_BITS 4u' in text
source='''#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#define PPS_DMA_RING_SIZE 16u
static struct { struct {uintptr_t write_addr;} ch[1]; } hardware;
#define dma_hw (&hardware)
static int pps_dma_channel=0;
static volatile uint32_t pps_dma_ring[PPS_DMA_RING_SIZE];
static uint32_t pps_dma_consumer;
static bool pps_capture_fault_pending,gps_pps_capture_valid,gps_pps_seen,gps_pps_tick;
static uint32_t gps_pps_capture_ticks;
'''+function[0]+'''
unsigned capture_ring_reference(unsigned producer,unsigned consumer,unsigned *next,unsigned *slot) {
    for(unsigned i=0;i<PPS_DMA_RING_SIZE;++i)pps_dma_ring[i]=0x100u+i;
    pps_dma_consumer=consumer;
    hardware.ch[0].write_addr=(uintptr_t)pps_dma_ring+4u*producer;
    pps_capture_fault_pending=gps_pps_capture_valid=gps_pps_seen=gps_pps_tick=false;
    pps_dma_poll();
    *next=pps_dma_consumer&15u;
    *slot=gps_pps_capture_ticks-0x100u;
    return pps_capture_fault_pending?2u:gps_pps_tick?1u:0u;
}
'''
Path(sys.argv[2]).write_text(source)
