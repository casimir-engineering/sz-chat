// The nameservers iOS uses now, through the public <resolv.h>. The C side owns struct __res_state, so its layout comes
// from the SDK.
#include <netinet/in.h>
#include <resolv.h>
#include <string.h>

// Fills `servers` (at most `max`) and `search` (NUL-separated names, ended by an empty one). Returns how many servers,
// or -1 when the system's configuration cannot be read.
int n0_dns_ios_read(struct sockaddr_storage *servers, int max, char *search, size_t search_len, int *ndots) {
    struct __res_state state;
    union res_sockaddr_union found[MAXNS];
    memset(&state, 0, sizeof state);
    memset(found, 0, sizeof found);
    memset(search, 0, search_len);
    if (res_ninit(&state) != 0) {
        return -1;
    }
    int count = res_getservers(&state, found, max < MAXNS ? max : MAXNS);
    for (int i = 0; i < count; i++) {
        memset(&servers[i], 0, sizeof servers[i]);
        if (found[i].sin.sin_family == AF_INET6) {
            memcpy(&servers[i], &found[i].sin6, sizeof found[i].sin6);
        } else if (found[i].sin.sin_family == AF_INET) {
            memcpy(&servers[i], &found[i].sin, sizeof found[i].sin);
        }
    }
    size_t used = 0;
    for (int i = 0; i < MAXDNSRCH && state.dnsrch[i]; i++) {
        size_t length = strlen(state.dnsrch[i]);
        if (length == 0 || used + length + 2 > search_len) {
            break;
        }
        memcpy(search + used, state.dnsrch[i], length);
        used += length + 1;
    }
    *ndots = state.ndots;
    res_ndestroy(&state); // closes the sockets (res_nclose) and frees what res_ninit allocated
    return count;
}
