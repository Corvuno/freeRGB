//! Which HID interfaces Windows says are attached. Neither opens a device nor
//! needs any rights. The `Linked` values in the registry are no substitute:
//! some installations do not have them.

/// Paths of the attached HID interfaces, sorted; empty when unknown.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn attached_hid() -> Vec<String> {
    use windows_sys::core::GUID;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW,
        CM_GET_DEVICE_INTERFACE_LIST_PRESENT as PRESENT, CR_BUFFER_SMALL, CR_SUCCESS,
    };
    /// GUID_DEVINTERFACE_HID
    const HID: GUID = GUID::from_u128(0x4d1e55b2_f16f_11cf_88cb_001111000030);
    // The list can grow between the two calls.
    for _ in 0..3 {
        let mut len = 0;
        // SAFETY: both pointers are valid for the call; no device is given.
        let size = unsafe {
            CM_Get_Device_Interface_List_SizeW(&mut len, &HID, std::ptr::null(), PRESENT)
        };
        if size != CR_SUCCESS {
            break;
        }
        let mut buffer = vec![0u16; len as usize];
        // SAFETY: the buffer has room for the `len` characters it is said to have.
        let got = unsafe {
            CM_Get_Device_Interface_ListW(&HID, std::ptr::null(), buffer.as_mut_ptr(), len, PRESENT)
        };
        match got {
            CR_SUCCESS => return names(&buffer),
            CR_BUFFER_SMALL => {}
            _ => break,
        }
    }
    Vec::new()
}

/// The names in a list where each ends with a zero.
#[cfg(any(windows, test))]
fn names(list: &[u16]) -> Vec<String> {
    let names = list.split(|c| *c == 0).filter(|name| !name.is_empty());
    let mut names: Vec<String> = names.map(String::from_utf16_lossy).collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_list_of_names_is_taken_apart() {
        let list: Vec<u16> = "b\0a\0\0".encode_utf16().collect();
        assert_eq!(super::names(&list), ["a", "b"]);
        assert!(super::names(&[0, 0]).is_empty());
    }
}
