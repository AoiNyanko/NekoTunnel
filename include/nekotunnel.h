/* NekoTunnel C ABI. UTF-8 inputs are borrowed for the duration of the call.
 * Each returned JSON string must be released once with neko_string_free.
 * Blocking operations belong on a worker thread. See docs/ACCESS.md. */
#ifndef NEKOTUNNEL_H
#define NEKOTUNNEL_H
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

char *neko_host_command(const char *request_json);
char *neko_ensure_identity(const char *path);
char *neko_connect_bridge(const char *params_json);
void neko_cancel_connect(uint64_t connect_id);
int32_t neko_bridge_alive(uint64_t handle);
char *neko_bridge_requests(uint64_t handle, const char *request_json);
void neko_bridge_close(uint64_t handle);
void neko_string_free(char *json);

#ifdef __cplusplus
}
#endif
#endif
