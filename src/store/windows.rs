use std::{ffi::c_void, fs, io, os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree},
    Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL,
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
        },
        DACL_SECURITY_INFORMATION, GetAce, GetTokenInformation, OWNER_SECURITY_INFORMATION,
        SECURITY_ATTRIBUTES, TOKEN_INFORMATION_CLASS, TOKEN_OWNER, TOKEN_QUERY, TOKEN_USER,
        TokenOwner, TokenUser,
    },
    Storage::FileSystem::CreateDirectoryW,
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

struct Local(*mut c_void);
impl Drop for Local {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}

fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let mut value: Vec<_> = path.as_os_str().encode_wide().collect();
    if value.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains NUL",
        ));
    }
    value.push(0);
    Ok(value)
}

fn user_sid() -> io::Result<String> {
    token_sid(TokenUser)
}

fn token_sid(kind: TOKEN_INFORMATION_CLASS) -> io::Result<String> {
    unsafe {
        let mut token = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut length = 0;
        GetTokenInformation(token, kind, ptr::null_mut(), 0, &mut length);
        let mut buffer = vec![0usize; (length as usize).div_ceil(std::mem::size_of::<usize>())];
        let ok = GetTokenInformation(token, kind, buffer.as_mut_ptr().cast(), length, &mut length);
        let error = io::Error::last_os_error();
        CloseHandle(token);
        if ok == 0 {
            return Err(error);
        }
        let sid = if kind == TokenUser {
            (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid
        } else {
            (*buffer.as_ptr().cast::<TOKEN_OWNER>()).Owner
        };
        sid_string(sid)
    }
}

unsafe fn sid_string(sid: *mut c_void) -> io::Result<String> {
    let mut value = ptr::null_mut();
    if sid.is_null() || unsafe { ConvertSidToStringSidW(sid, &mut value) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _memory = Local(value.cast());
    let mut len = 0;
    while unsafe { *value.add(len) } != 0 {
        len += 1;
    }
    String::from_utf16(unsafe { std::slice::from_raw_parts(value, len) })
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid SID"))
}

pub(crate) fn create_private_dir(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => return check_private(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        if !parent.exists() {
            create_private_dir(parent)?;
        }
    }
    let sid = user_sid()?;
    // A protected DACL is applied at creation, before any key or database exists.
    let sddl = format!("O:{sid}D:P(A;OICI;FA;;;{sid})")
        .encode_utf16()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let name = wide(path)?;
    unsafe {
        let mut descriptor = ptr::null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let _memory = Local(descriptor);
        let security = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        if CreateDirectoryW(name.as_ptr(), &security) == 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::AlreadyExists {
                return Err(error);
            }
        }
    }
    check_private(path)
}

pub(super) fn check_private(path: &Path) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    let meta = fs::symlink_metadata(path)?;
    if meta.file_attributes() & 0x400 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "workspace paths cannot be reparse points",
        ));
    }
    let expected = user_sid()?;
    // Elevated processes can create user-restricted children owned by their token's default owner.
    let default_owner = token_sid(TokenOwner)?;
    let name = wide(path)?;
    unsafe {
        let mut owner = ptr::null_mut();
        let mut acl: *mut ACL = ptr::null_mut();
        let mut descriptor = ptr::null_mut();
        let code = GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            &mut acl,
            ptr::null_mut(),
            &mut descriptor,
        );
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        let _memory = Local(descriptor);
        if owner.is_null()
            || ![expected.as_str(), default_owner.as_str()].contains(&sid_string(owner)?.as_str())
            || acl.is_null()
            || (*acl).AceCount == 0
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "workspace must have a private current-user ACL",
            ));
        }
        let mut inherits_to_children = !meta.is_dir();
        for index in 0..(*acl).AceCount {
            let mut ace = ptr::null_mut();
            if GetAce(acl, index.into(), &mut ace) == 0 {
                return Err(io::Error::last_os_error());
            }
            let header = &*ace.cast::<ACE_HEADER>();
            // Restrict accepted ACLs to ordinary grants to this user. Unknown ACE types fail closed.
            if header.AceType != 0
                || usize::from(header.AceSize) < std::mem::size_of::<ACCESS_ALLOWED_ACE>()
            {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "unsupported workspace access rule",
                ));
            }
            if header.AceFlags & 0x0b == 0x03 {
                inherits_to_children = true;
            }
            let grant = &*ace.cast::<ACCESS_ALLOWED_ACE>();
            let trustee = ptr::addr_of!(grant.SidStart).cast_mut().cast();
            if sid_string(trustee)? != expected {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "workspace access is not limited to the current user",
                ));
            }
        }
        if !inherits_to_children {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "workspace ACL must protect newly created children",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn creation_is_private_and_inheritance_protects_children() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("private");
        create_private_dir(&d).unwrap();
        fs::write(d.join("secret"), b"example").unwrap();
        check_private(&d.join("secret")).unwrap();
        create_private_dir(&d).unwrap();
    }
    #[test]
    fn default_owner_does_not_gain_an_access_grant() {
        let user = user_sid().unwrap();
        let owner = token_sid(TokenOwner).unwrap();
        if owner == user {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("private");
        create_private_dir(&d).unwrap();
        let grant = format!("*{owner}:(RX)");
        let result = std::process::Command::new("icacls")
            .arg(&d)
            .arg("/grant")
            .arg(grant)
            .output()
            .unwrap();
        assert!(result.status.success());
        assert!(check_private(&d).is_err());
    }

    #[test]
    fn rejects_public_acl_without_changing_it() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("private");
        create_private_dir(&d).unwrap();
        let result = std::process::Command::new("icacls")
            .arg(&d)
            .args(["/grant", "*S-1-1-0:(RX)"])
            .output()
            .unwrap();
        assert!(result.status.success());
        assert!(check_private(&d).is_err());
        assert!(create_private_dir(&d).is_err());
    }
}
