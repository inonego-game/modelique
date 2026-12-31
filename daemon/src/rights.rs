/* BLOCK_HEADER_BEGIN =======================================================================
File    : rights.rs
Updated : 2026-12-30

# Description
Whether this process has more rights than the other processes of its user.

# Notes and constraints
Such a process runs its commands itself and starts no daemon. A daemon with its rights would run
what a process without them asks for: that one can read the file with the token, and a daemon of
its own name would not keep it out. Only Windows is asked, where "run as administrator" raises a
process of the same user; elsewhere a daemon of root is of another home or behind a file that only
root reads.
========================================================================= BLOCK_HEADER_END */

// ----------------------------------------------------------------------
/// Whether this process was raised above the rest of its user. Where the
/// system does not tell, it was not.
// ----------------------------------------------------------------------
pub(crate) fn raised() -> bool {
    #[cfg(windows)]
    {
        // Full: there is also a token with fewer rights, which the other processes of the user run with.
        // A user who has one token only, as with UAC off, gets another answer.
        const FULL: u32 = 2;
        windows::elevation_type() == Some(FULL)
    }
    #[cfg(not(windows))]
    false
}

#[cfg(windows)]
mod windows {
    use std::ffi::c_void;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    use std::ptr;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> RawHandle;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(process: RawHandle, access: u32, token: *mut RawHandle) -> i32;
        fn GetTokenInformation(
            token: RawHandle,
            class: i32,
            information: *mut c_void,
            length: u32,
            written: *mut u32,
        ) -> i32;
    }

    // --------------------------------------------------------------------------------
    /// TOKEN_ELEVATION_TYPE of this process: 1 one token only, 2 raised,
    /// 3 the one with fewer rights of two; None where it cannot be asked.
    // --------------------------------------------------------------------------------
    pub(super) fn elevation_type() -> Option<u32> {
        const QUERY: u32 = 8;
        const ELEVATION_TYPE: i32 = 18;

        let mut token = ptr::null_mut();
        // SAFETY: the first call gives a handle that is not to be closed, the second writes one handle.
        let opened = unsafe { OpenProcessToken(GetCurrentProcess(), QUERY, &mut token) };
        if opened == 0 {
            return None;
        }
        // SAFETY: the handle was just opened and nothing else holds it.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };

        let (mut kind, mut written) = (0u32, 0u32);
        // SAFETY: this class is one 32 bit number, and as much room is said to be there.
        let told = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                ELEVATION_TYPE,
                (&raw mut kind).cast(),
                size_of::<u32>() as u32,
                &mut written,
            )
        };
        (told != 0).then_some(kind)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::windows::elevation_type;

    #[test]
    fn the_system_tells_how_the_rights_were_given() {
        let kind = elevation_type();
        println!("elevation type {kind:?}");
        assert!(matches!(kind, Some(1..=3)), "{kind:?}");
    }
}
