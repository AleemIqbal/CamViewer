//! Keeping a saved login unreadable to other people and other devices. Windows ties it to the user's account
//! (DPAPI), Android to a key in the phone's key store that cannot leave it. Nothing is saved where neither works.
#[cfg(windows)]
mod system {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
    fn run(data: &[u8], seal: bool) -> Option<Vec<u8>> {
        let from = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut to = CRYPT_INTEGER_BLOB::default();
        // The answer is Windows' own memory: copy it, then clear it and give it back.
        unsafe {
            if seal { CryptProtectData(&from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to) }
            else { CryptUnprotectData(&from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to) }.ok()?;
            let made = std::slice::from_raw_parts_mut(to.pbData, to.cbData as usize);
            let out = made.to_vec();
            made.fill(0);
            LocalFree(Some(HLOCAL(to.pbData.cast())));
            Some(out)
        }
    }
    pub fn seal(data: &[u8]) -> Option<Vec<u8>> { run(data, true) }
    pub fn open(data: &[u8]) -> Option<Vec<u8>> { run(data, false) }
}
#[cfg(target_os = "android")]
use crate::android::vault as system;
#[cfg(not(any(windows, target_os = "android")))]
mod system {
    pub fn seal(_: &[u8]) -> Option<Vec<u8>> { None }
    pub fn open(_: &[u8]) -> Option<Vec<u8>> { None }
}
pub use system::{open, seal};

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn round_trip() {
        let sealed = super::seal(b"a secret").unwrap();
        assert!(!sealed.windows(8).any(|w| w == b"a secret"));
        assert_eq!(super::open(&sealed).unwrap(), b"a secret");
        let mut broken = sealed.clone();
        let middle = broken.len() / 2;
        broken[middle] ^= 1;
        assert!(super::open(&broken).is_none());
    }
}
