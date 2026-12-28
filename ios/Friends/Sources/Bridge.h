#include <stdint.h>
#include <stdbool.h>

void friends_start(void);
void friends_foreground(bool active);
void friends_reply(uint64_t id, const char *data);
bool friends_send(const char *data);
#import "CallGuard.h"
