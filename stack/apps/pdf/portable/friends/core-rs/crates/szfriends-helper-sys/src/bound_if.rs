//! UDP sockets of this process bound to one interface after the fact (ADR 0027 rule 6, around a VPN): iroh opens its
//! own sockets and offers no hook on them, so the helper finds them by their port among the process's descriptors and
//! sets `IP_BOUND_IF` / `IPV6_BOUND_IF` (read by the kernel at every send of an unconnected socket). macOS
//! only; elsewhere nothing is bound.
//!
//! Android: [`bind_udp_to_network`] puts the UDP sockets on `ports` on one network of the phone (mobile data beside
//! Wi-Fi), as `Network.bindSocket` does, through the NDK's `android_setsocknetwork` (API 23).

/// Binds this process's UDP sockets on `ports` to interface `index` (`None` or 0: unbinds them, the system's routes
/// again). How many went out another way until now.
#[cfg(target_os = "macos")]
pub fn bind_udp(ports: &[u16], index: Option<u32>) -> usize {
    if ports.is_empty() {
        return 0;
    }
    let value: libc::c_uint = index.unwrap_or(0);
    udp_sockets(ports)
        .into_iter()
        .filter(|&(fd, ipv6)| {
            let (level, name) =
                if ipv6 { (libc::IPPROTO_IPV6, libc::IPV6_BOUND_IF) } else { (libc::IPPROTO_IP, libc::IP_BOUND_IF) };
            let size = std::mem::size_of_val(&value) as libc::socklen_t;
            let (mut before, mut length): (libc::c_uint, _) = (0, size);
            // SAFETY: `before` and `length` are valid for writes of their sizes.
            let read = unsafe {
                libc::getsockopt(fd, level, name, (&mut before as *mut libc::c_uint).cast(), &mut length) == 0
            };
            if read && before == value {
                return false;
            }
            // SAFETY: `value` lives across the call and `size` is its size; a descriptor closed meanwhile fails.
            unsafe { libc::setsockopt(fd, level, name, (&value as *const libc::c_uint).cast(), size) == 0 }
        })
        .count()
}

#[cfg(not(target_os = "macos"))]
pub fn bind_udp(_ports: &[u16], _index: Option<u32>) -> usize {
    0
}

/// This process's UDP sockets on one of `ports`, with whether each is IPv6.
#[cfg(target_os = "macos")]
fn udp_sockets(ports: &[u16]) -> Vec<(i32, bool)> {
    let mut fds = vec![libc::proc_fdinfo { proc_fd: 0, proc_fdtype: 0 }; 4096];
    let size = (fds.len() * std::mem::size_of::<libc::proc_fdinfo>()) as libc::c_int;
    // SAFETY: the buffer holds `size` bytes; the kernel writes at most that many and says how many it wrote.
    let written =
        unsafe { libc::proc_pidinfo(libc::getpid(), libc::PROC_PIDLISTFDS, 0, fds.as_mut_ptr().cast(), size) };
    let count = (written.max(0) as usize / std::mem::size_of::<libc::proc_fdinfo>()).min(fds.len());
    let mut found = Vec::new();
    for info in &fds[..count] {
        if info.proc_fdtype != libc::PROX_FDTYPE_SOCKET as u32 {
            continue;
        }
        let fd = info.proc_fd;
        let mut kind: libc::c_int = 0;
        let mut length = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
        // SAFETY: `kind` and `length` are valid for writes of their sizes.
        let read = unsafe {
            libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_TYPE, (&mut kind as *mut libc::c_int).cast(), &mut length)
        };
        if read != 0 || kind != libc::SOCK_DGRAM {
            continue;
        }
        // SAFETY: an all-zero sockaddr_storage is a valid value.
        let mut address: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
        let mut length = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
        // SAFETY: the kernel writes at most `length` bytes into `address`.
        let named = unsafe { libc::getsockname(fd, (&mut address as *mut libc::sockaddr_storage).cast(), &mut length) };
        if named != 0 {
            continue;
        }
        // A socket on one interface's own address (a Mac's other local network, szfriends-iroh's `subnets.rs`) stays
        // as it is: only the unspecified ones go around.
        let (port, ipv6, unspecified) = match libc::c_int::from(address.ss_family) {
            libc::AF_INET => {
                // SAFETY: the family says which layout the kernel wrote; sockaddr_storage is large and aligned enough.
                let v4 = unsafe { *(&address as *const _ as *const libc::sockaddr_in) };
                (u16::from_be(v4.sin_port), false, v4.sin_addr.s_addr == 0)
            }
            libc::AF_INET6 => {
                // SAFETY: as above.
                let v6 = unsafe { *(&address as *const _ as *const libc::sockaddr_in6) };
                (u16::from_be(v6.sin6_port), true, v6.sin6_addr.s6_addr == [0; 16])
            }
            _ => continue,
        };
        if ports.contains(&port) && unspecified {
            found.push((fd, ipv6));
        }
    }
    found
}

/// Android: binds this process's UDP sockets on `ports` to the network whose handle is `network`
/// (`Network.getNetworkHandle()`), as `Network.bindSocket` would. How many it bound, or the first refusal's errno
/// (`EPERM`: a VPN that keeps this app in refuses any other network).
#[cfg(target_os = "android")]
pub fn bind_udp_to_network(ports: &[u16], network: u64) -> Result<usize, i32> {
    if ports.is_empty() {
        return Ok(0);
    }
    let Some(set) = android::setsocknetwork() else { return Err(libc::ENOSYS) };
    let mut bound = 0;
    for fd in android::udp_sockets(ports) {
        // SAFETY: `set` is the NDK's `android_setsocknetwork(net_handle_t, int)`; a descriptor closed meanwhile fails.
        if unsafe { set(network, fd) } != 0 {
            return Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EINVAL));
        }
        bound += 1;
    }
    Ok(bound)
}

#[cfg(not(target_os = "android"))]
pub fn bind_udp_to_network(_ports: &[u16], _network: u64) -> Result<usize, i32> {
    Ok(0)
}

#[cfg(target_os = "android")]
mod android {
    use std::sync::OnceLock;

    pub(super) type SetSockNetwork = unsafe extern "C" fn(u64, libc::c_int) -> libc::c_int;

    /// `android_setsocknetwork` from libandroid.so (a public NDK library), looked up once.
    pub(super) fn setsocknetwork() -> Option<SetSockNetwork> {
        static FOUND: OnceLock<usize> = OnceLock::new();
        let address = *FOUND.get_or_init(|| {
            // SAFETY: both names are NUL-terminated; a missing library or symbol is a null pointer, checked below.
            unsafe {
                let library = libc::dlopen(b"libandroid.so\0".as_ptr().cast(), libc::RTLD_NOW);
                if library.is_null() {
                    return 0;
                }
                libc::dlsym(library, b"android_setsocknetwork\0".as_ptr().cast()) as usize
            }
        });
        // SAFETY: a non-null address is that function, whose signature the NDK's <android/multinetwork.h> gives.
        (address != 0).then(|| unsafe { std::mem::transmute::<usize, SetSockNetwork>(address) })
    }

    /// This process's UDP sockets on one of `ports`, from its descriptors in /proc/self/fd.
    pub(super) fn udp_sockets(ports: &[u16]) -> Vec<libc::c_int> {
        let Ok(entries) = std::fs::read_dir("/proc/self/fd") else { return Vec::new() };
        let mut found = Vec::new();
        for entry in entries.flatten() {
            let Some(fd) = entry.file_name().to_str().and_then(|n| n.parse::<libc::c_int>().ok()) else { continue };
            let mut kind: libc::c_int = 0;
            let mut length = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
            // SAFETY: `kind` and `length` are valid for writes of their sizes; a descriptor that is no socket fails.
            let read = unsafe {
                libc::getsockopt(
                    fd,
                    libc::SOL_SOCKET,
                    libc::SO_TYPE,
                    (&mut kind as *mut libc::c_int).cast(),
                    &mut length,
                )
            };
            if read != 0 || kind != libc::SOCK_DGRAM {
                continue;
            }
            // SAFETY: an all-zero sockaddr_storage is a valid value.
            let mut address: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
            let mut length = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
            // SAFETY: the kernel writes at most `length` bytes into `address`.
            let named =
                unsafe { libc::getsockname(fd, (&mut address as *mut libc::sockaddr_storage).cast(), &mut length) };
            if named != 0 {
                continue;
            }
            let port = match libc::c_int::from(address.ss_family) {
                // SAFETY: the family says which layout the kernel wrote; sockaddr_storage is large and aligned enough.
                libc::AF_INET => u16::from_be(unsafe { *(&address as *const _ as *const libc::sockaddr_in) }.sin_port),
                // SAFETY: as above.
                libc::AF_INET6 => {
                    u16::from_be(unsafe { *(&address as *const _ as *const libc::sockaddr_in6) }.sin6_port)
                }
                _ => continue,
            };
            if ports.contains(&port) {
                found.push(fd);
            }
        }
        found
    }
}
