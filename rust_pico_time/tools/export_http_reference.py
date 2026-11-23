"""Compile the original C HTTP receive callback against host-only transport stubs."""
from pathlib import Path
import sys

source=Path(sys.argv[1]).read_text()
start=source.index('typedef struct {\n    char request[160];')
end=source.index('} http_conn_state_t;',start)+len('} http_conn_state_t;')
state=source[start:end]
start=source.index('static err_t http_recv(void *arg, struct tcp_pcb *tpcb, struct pbuf *p, err_t err) {')
end=source.index('\nstatic err_t http_accept(',start)
callback=source[start:end]
prefix='''
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
typedef uint16_t u16_t;
typedef int err_t;
#define ERR_OK 0
#define ERR_ABRT -1
#define HTTP_HEALTH_CAPACITY 6400u
struct tcp_pcb { int unused; };
struct pbuf { u16_t tot_len; const uint8_t *bytes; };
static uint32_t http_request_count,http_error_count;
static const char http_dashboard[]="<html></html>";
'''
stubs='''
static http_conn_state_t connection;
static uint8_t route;
static uint8_t pbuf_get_at(struct pbuf *p,u16_t index) { return p->bytes[index]; }
static void pbuf_copy_partial(struct pbuf *p,void *out,u16_t n,u16_t offset) { memcpy(out,p->bytes+offset,n); }
static void pbuf_free(struct pbuf *p) { (void)p; }
static void tcp_recved(struct tcp_pcb *t,u16_t n) { (void)t;(void)n; }
static void tcp_abort(struct tcp_pcb *t) { (void)t; }
static void *mem_malloc(size_t size) { return malloc(size); }
static void *mem_trim(void *ptr,size_t size) { (void)size;return ptr; }
static err_t http_close_connection(struct tcp_pcb *t,http_conn_state_t *s) { (void)t;(void)s;return ERR_OK; }
static int http_build_health_json(char *out,size_t size) { (void)size;memcpy(out,"{}",3);return 2; }
static err_t http_send_response(struct tcp_pcb *t,const char *type,int status,const char *body,size_t size) {
    (void)t;(void)size;connection.response=body;
    route=status==400?4:status==404?3:strcmp(type,"application/json")==0?2:1;
    return ERR_OK;
}
'''
wrapper='''
void http_reference_reset(void) {
    free(connection.owned_body);memset(&connection,0,sizeof(connection));
    http_request_count=0;http_error_count=0;route=0;
}
uint8_t http_reference_feed(const uint8_t *bytes,uint16_t size) {
    struct tcp_pcb pcb={0};struct pbuf p={size,bytes};
    (void)http_recv(&connection,&pcb,&p,ERR_OK);return route;
}
uint32_t http_reference_eof_errors(void) {
    struct tcp_pcb pcb={0};(void)http_recv(&connection,&pcb,NULL,ERR_OK);
    return http_error_count;
}
'''
Path(sys.argv[2]).write_text(prefix+state+stubs+callback+wrapper)
