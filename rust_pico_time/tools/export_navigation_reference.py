"""Extract original GSA/GSV helpers for host-only comparisons."""
from pathlib import Path
import sys
s=Path(sys.argv[1]).read_text()
def part(start,end):
    a=s.index(start);return s[a:s.index(end,a)]
prefix='''
#include <stdint.h>
#include <stdbool.h>
#include <string.h>
#include "gps_validation.h"
typedef struct {
 uint8_t gsv_gps,gsv_glo,gsv_gal,gsv_bds,gsv_qzss;
 uint8_t gsa_fix_gps,gsa_fix_glo,gsa_fix_gal,gsa_fix_bds,gsa_fix_gn;
 uint8_t nmea_used_gps,nmea_used_glo,nmea_used_gal,nmea_used_bds,nmea_used_gn;
 float pdop,hdop,vdop;
} gps_stats_t;
static gps_stats_t stats;
'''
helpers=part('static int split_fields(char *line, char *fields[], int max_fields) {','static bool nmea_checksum_valid(')
helpers+=part('static void update_gsv_count(const char *talker, uint8_t count, gps_stats_t *stats) {','static bool parse_rmc(')
wrapper='''
void navigation_reference_reset(void) {memset(&stats,0,sizeof(stats));stats.pdop=stats.hdop=stats.vdop=-1;}
bool navigation_reference_step(char *line,uint8_t *view,uint8_t *used,uint8_t *fix,float *dop) {
 bool ok=false;
 if (strlen(line)>=6 && memcmp(line+3,"GSA",3)==0) ok=parse_gsa(line,&stats);
 if (strlen(line)>=6 && memcmp(line+3,"GSV",3)==0) ok=parse_gsv(line,&stats);
 uint8_t v[6]={stats.gsv_gps,stats.gsv_glo,stats.gsv_gal,stats.gsv_bds,stats.gsv_qzss,0};
 uint8_t u[6]={stats.nmea_used_gps,stats.nmea_used_glo,stats.nmea_used_gal,stats.nmea_used_bds,0,stats.nmea_used_gn};
 uint8_t f[6]={stats.gsa_fix_gps,stats.gsa_fix_glo,stats.gsa_fix_gal,stats.gsa_fix_bds,0,stats.gsa_fix_gn};
 memcpy(view,v,6);memcpy(used,u,6);memcpy(fix,f,6);
 dop[0]=stats.pdop;dop[1]=stats.hdop;dop[2]=stats.vdop;return ok;
}
'''
Path(sys.argv[2]).write_text(prefix+helpers+wrapper)
