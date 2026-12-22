/* The Apple framework calls the Rust helper needs on macOS (ADR 0028 § 1), behind a plain C interface that
 * src/macos/mod.rs wraps. Each one mirrors the Objective-C helper's own (service/helper/SZFriendsPeerCheck.m,
 * service/identity/SZFriendsEnvironmentPolicy.m, SZFriendsKeychainKeyStore.m, nearby/SZFriendsWakeMonitor.m). */

#ifndef SZF_MAC_GLUE_H
#define SZF_MAC_GLUE_H

#include <stddef.h>
#include <stdint.h>

/* This process's signing Team ID (any non-empty string the signature carries), copied with its NUL into `out`.
 * Returns its length, 0 for an ad hoc or unsigned build, -1 when it does not fit. */
int szf_mac_own_team(char *out, size_t cap);

/* What the kernel says about the other end of the connected Unix socket `fd`. Returns 1 when the uid was read. */
int szf_mac_peer_credentials(int fd, uint32_t *uid, int32_t *pid, uint32_t token[8], int *has_token);

/* Whether the process named by the audit token satisfies the code requirement `requirement`, checked without network
 * access (SZFriendsSecurityRequirementChecker). 1 yes, 0 no or unknown. */
int szf_mac_peer_satisfies(const uint32_t token[8], const char *requirement);

/* The executable of the process named by the audit token (or, without one, by `pid`). Returns its length, 0 when the
 * kernel cannot say. */
int szf_mac_peer_path(const uint32_t token[8], int has_token, int32_t pid, char *out, size_t cap);

/* SZFriendsBuildNumber and CFBundleVersion of the property list at `path`, read only when it is a regular file of at
 * most 64 KiB (no final symlink, no pipe). Returns how many of `out`'s two slots were written (zeros left out). */
int szf_mac_plist_builds(const char *path, uint64_t out[2]);

/* The Keychain item <service, account> of the login keychain, as SZFriendsKeychainKeyStore reads, adds and deletes
 * it: never with a prompt (the interaction switch off under one process-wide lock, kSecUseAuthenticationUIFail and a
 * non-interactive LAContext). Each returns an OSStatus: errSecSuccess, errSecItemNotFound, or why not. A read copies
 * the secret into `out` and its length into `length`; one larger than `cap` is errSecDecode. */
int32_t szf_mac_keychain_read(const char *service, const char *account, uint8_t *out, size_t cap, size_t *length);
int32_t szf_mac_keychain_add(const char *service, const char *account, const uint8_t *bytes, size_t length);
int32_t szf_mac_keychain_delete(const char *service, const char *account);

/* Sleep and wake (IORegisterForSystemPower) and network path changes (nw_path_monitor), each on a serial queue of
 * its own. `event` is 0 before sleep, 1 after wake, 2 for a network change. The callback never runs once unwatch
 * returned. NULL when the watch could not be set up. Before sleep the system waits for the callback to return
 * (SZFriendsWakeMonitor), so the callback may hold the sleep a moment while the service flushes; it must be bounded. */
typedef void (*szf_mac_event_fn)(void *context, int event);
void *szf_mac_power_watch(szf_mac_event_fn callback, void *context);
void szf_mac_power_unwatch(void *watch);
void *szf_mac_network_watch(szf_mac_event_fn callback, void *context);
void szf_mac_network_unwatch(void *watch);

/* Nearby (nearby.m, bluetooth.m; ADR 0028 § 1): Bonjour and AWDL through Network.framework (NWListener per entry,
 * NWBrowser, NWConnection: the iOS shape, SZFriendsNetworkAdapter.m's rules), the CoreBluetooth radio
 * (SZFriendsCoreBluetoothRadio.m) and the byte streams both open. Everything they report goes to one process-wide
 * sink, from their own queues and threads: `kind` says what, `id` a stream, dial, PSM or flag, `text` a name or a
 * small JSON object, `bytes` a stream's bytes. The sink is set once, before anything starts. */
typedef void (*szf_mac_nearby_fn)(void *context, int kind, uint64_t id, const char *text, const uint8_t *bytes,
                                  size_t length);
void szf_mac_nearby_set_sink(szf_mac_nearby_fn sink, void *context);

enum {
    SZF_NET_READY = 1,     /* the browser runs */
    SZF_NET_DENIED = 2,    /* Local Network access refused */
    SZF_NET_FAILED = 3,    /* text: why, for the log */
    SZF_NET_FOUND = 4,     /* text: {"name","txt":[[key,hex]],"p2p":bool,"interfaces":"en0, awdl0"} */
    SZF_NET_LOST = 5,      /* text: the name */
    SZF_NET_ACCEPTED = 6,  /* id: stream; text: {"name","ip","scope","p2p"} */
    SZF_NET_OPENED = 7,    /* id: dial; text: {"stream":n or 0,"p2p":bool} */
    SZF_NET_RADIO = 8,     /* id: 1 when Wi-Fi (or AWDL) can work, 0 when not */
    SZF_NEARBY_LOG = 9,    /* text: one line for the helper's log */
    SZF_BT_POWER = 20,     /* id: 0 unknown, 1 on, 2 off, 3 unauthorized, 4 unsupported */
    SZF_BT_DISCOVERED = 21, /* id: 1 public; text: the peripheral */
    SZF_BT_READ = 22,      /* text: {"peripheral", "value"?, "public"?} or {"peripheral", "services":[{"value"?, "public"?}]} (hex) */
    SZF_BT_PUBLISHED = 23, /* id: psm (0: failed); text: "1" public, "0" hidden */
    SZF_BT_ACCEPTED = 24,  /* id: stream; text: {"public":bool,"peer":uuid} */
    SZF_BT_OPENED = 25,    /* id: dial; text: the stream id, "0" when none */
    SZF_STREAM_BYTES = 40, /* id: stream; bytes */
    SZF_STREAM_CLOSED = 41 /* id: stream; nothing more comes for it */
};

/* The network discovery, one per process. Registering a name again replaces its TXT on the same listener; a
 * withdrawn entry leaves the air but keeps accepting until it is unregistered. Peer-to-peer Wi-Fi (AWDL) is included
 * only while this Mac is on no Wi-Fi network (ADR 0021, 0022): the glue follows the path itself. */
int szf_mac_net_register(const char *service_type, const char *name, const char *const *keys,
                         const char *const *values, size_t count);
void szf_mac_net_withdraw(const char *name);
void szf_mac_net_unregister(const char *name);
void szf_mac_net_browse(const char *service_type);
/* Ends browsing and every listener. */
void szf_mac_net_stop(void);
/* Connects to a found instance over TCP: the LAN where it was seen there, else peer-to-peer Wi-Fi. SZF_NET_OPENED
 * answers, within 10 s. */
void szf_mac_net_connect(const char *name, uint64_t dial);
/* The addresses a found instance has on the LAN (not AWDL), resolved through DNS-SD within `timeout_ms`: one per line,
 * an IPv6 link-local one as "fe80::1%<interface index>". Blocks the caller. Returns the length written. */
int szf_mac_net_resolve(const char *name, int timeout_ms, char *out, size_t cap);
/* 1 while this Mac is on a Wi-Fi network (joined, with or without an address): the owner's rule's side. */
int szf_mac_net_on_wifi(void);

/* A stream's bytes out, in order, and its end after them. Any thread. */
void szf_mac_stream_write(uint64_t id, const uint8_t *bytes, size_t length);
void szf_mac_stream_close(uint64_t id);

/* This Mac's networks, VPN and power for STATUS (SZFriendsLocalStatus.m), as the JSON object
 * nearby::platform_status reads: never scans, never prompts (the SSID only where the system already lets this
 * process read it). Returns the length written, 0 when it does not fit. */
int szf_mac_local_status(char *out, size_t cap);

/* The CoreBluetooth radio, one per process. Authorization is read without a prompt: 0 not determined, 1 restricted,
 * 2 denied, 3 allowed. power_up creates the managers (what may prompt); power_down releases everything. */
int szf_mac_bt_authorization(void);
void szf_mac_bt_power_up(void);
void szf_mac_bt_power_down(void);
void szf_mac_bt_start_scanning(void);
void szf_mac_bt_stop_scanning(void);
void szf_mac_bt_advertise(const uint8_t *presence, size_t presence_length, const uint8_t *public_value,
                          size_t public_length, int has_public);
void szf_mac_bt_stop_advertising(void);
void szf_mac_bt_publish(int public_entry);
void szf_mac_bt_unpublish(uint16_t psm);
void szf_mac_bt_read(const char *peripheral, int public_entry);
void szf_mac_bt_open(const char *peripheral, uint16_t psm, uint64_t dial);

/* File previews and pictures (media.m). */
/* A file's preview drawn by QuickLook, straight-alpha RGBA fitted to `max_side`, into `out` (width * height * 4 bytes
 * of `cap`). `type_identifier` (a UTI, or NULL) names the type when the file's name does not. Blocks up to
 * `timeout_ms`, then cancels the render. 1 when a picture came, 0 otherwise (a type QuickLook cannot draw). */
int szf_mac_thumbnail(const char *path, const char *type_identifier, uint32_t max_side, uint32_t timeout_ms,
                      uint8_t *out, size_t cap, uint32_t *width, uint32_t *height);
/* The UTI a file name's extension declares, NUL-terminated into `out`; its length, 0 when none is declared. */
int szf_mac_type_identifier(const char *file_name, char *out, size_t cap);

/* Why a picture failed (SZFriendsPictureFailure's reasons the pipeline can give). */
enum {
    SZF_PICTURE_OK = 0,
    SZF_PICTURE_CROP_OFF_IMAGE = 1,
    SZF_PICTURE_TOO_MANY_BYTES = 2,
    SZF_PICTURE_TOO_MANY_PIXELS = 3,
    SZF_PICTURE_BOMB = 4,
    SZF_PICTURE_UNREADABLE = 5,
    SZF_PICTURE_RECEIVED_INVALID = 6,
    SZF_PICTURE_ENCODE = 7,
};
/* The person's own photo (JPEG, PNG, HEIC or WebP, at most 5 MiB) as a 256 x 256 baseline sRGB JPEG of at most
 * 48 KiB without metadata, cropped to the square at (x, y) of `side` displayed pixels, or the centred largest square
 * without `has_crop`. Writes `*out_length` bytes of `out` on SZF_PICTURE_OK. */
int szf_mac_picture_own(const uint8_t *bytes, size_t length, int has_crop, double x, double y, double side,
                        uint8_t *out, size_t cap, size_t *out_length);
/* A friend's picture: checked as a baseline 256 x 256 JPEG of at most 48 KiB by its markers, then re-encoded. */
int szf_mac_picture_received(const uint8_t *bytes, size_t length, uint8_t *out, size_t cap, size_t *out_length);

/* System notifications (notify.m), under this process's bundle. start: 0 when this process has no bundle to post
 * under (nothing then works). Responses and permission changes come on a private queue. */
typedef void (*szf_mac_notify_response_fn)(void *context, const char *key, const char *action, const char *text);
typedef void (*szf_mac_notify_permission_fn)(void *context);
int szf_mac_notify_start(szf_mac_notify_response_fn on_response, szf_mac_notify_permission_fn on_permission,
                         void *context);
/* 0 not asked, 1 denied, 2 granted: the last answer read, read again when older than 5 s. */
int szf_mac_notify_permission(void);
void szf_mac_notify_ask(void);
/* The request as notify::Request::to_json gives it. */
void szf_mac_notify_post(const char *request_json);
void szf_mac_notify_withdraw(const char *thread);
/* The app at `app_path` (or NULL) on `url`, else the scheme's app, else ShenzhenPDF's scheme: on a queue of its own,
 * so the caller never waits for LaunchServices. open_now does the same before it returns (a process about to exit). */
void szf_mac_notify_open(const char *url, const char *app_path);
void szf_mac_notify_open_now(const char *url, const char *app_path);
/* For a helper macOS launched for a click or a reply while another helper serves (as
 * SZFriendsNotifyForwardLaunchResponse): waits up to `seconds` on this thread's run loop for the response that launched this process, then calls `fn` once
 * with "open" or "reply", the reply's text (or NULL) and the notification's request JSON as posted (or NULL). Returns
 * 1 when a response came, 0 otherwise (none, or no bundle). Never call it in a process that started the poster. */
typedef void (*szf_mac_notify_launch_fn)(void *context, const char *action, const char *text, const char *request_json);
int szf_mac_notify_launch_response(double seconds, szf_mac_notify_launch_fn fn, void *context);

#endif
