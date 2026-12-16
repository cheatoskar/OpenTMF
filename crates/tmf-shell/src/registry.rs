//! Minimal registry abstraction: whole key trees below a "classes" root, so association code can be tested
//! against memory and run against the real per-user hive.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum Value {
    Str(String),
    ExpandStr(String),
    Dword(u32),
    Binary(Vec<u8>),
}

/// One key: its values (the default value has the name `""`) and its subkeys.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tree {
    pub values: BTreeMap<String, Value>,
    pub children: BTreeMap<String, Tree>,
}

impl Tree {
    /// Sets a value at `path` (subkey names separated by `\`; empty = this key), creating subkeys.
    pub fn set(&mut self, path: &str, name: &str, v: Value) {
        let mut node = self;
        for part in path.split('\\').filter(|p| !p.is_empty()) {
            node = node.children.entry(part.to_string()).or_default();
        }
        node.values.insert(name.to_string(), v);
    }

    pub fn get(&self, path: &str, name: &str) -> Option<&Value> {
        let mut node = self;
        for part in path.split('\\').filter(|p| !p.is_empty()) {
            node = node.children.get(part)?;
        }
        node.values.get(name)
    }

    pub fn get_str(&self, path: &str, name: &str) -> Option<&str> {
        match self.get(path, name)? {
            Value::Str(s) | Value::ExpandStr(s) => Some(s),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hive {
    /// Current user: the only one this crate ever writes.
    User,
    /// Whole machine: read only (shows what the installed original registered).
    Machine,
}

pub type Result<T> = std::result::Result<T, String>;

/// Access to the class keys of a hive. `key` is relative to the classes root (`tmtp`, `.gbx`).
pub trait Registry {
    fn read_tree(&self, hive: Hive, key: &str) -> Result<Option<Tree>>;
    /// Replaces the whole tree below `key` (user hive only).
    fn write_tree(&mut self, key: &str, tree: &Tree) -> Result<()>;
    fn delete_tree(&mut self, key: &str) -> Result<()>;
    /// Tells the shell that associations changed (no-op where there is no shell).
    fn notify_changed(&mut self) {}
}

/// In-memory registry for tests.
#[derive(Default)]
pub struct MemRegistry {
    pub user: BTreeMap<String, Tree>,
    pub machine: BTreeMap<String, Tree>,
    pub notified: u32,
}

impl Registry for MemRegistry {
    fn read_tree(&self, hive: Hive, key: &str) -> Result<Option<Tree>> {
        let map = if hive == Hive::User { &self.user } else { &self.machine };
        Ok(map.get(&key.to_ascii_lowercase()).cloned())
    }
    fn write_tree(&mut self, key: &str, tree: &Tree) -> Result<()> {
        self.user.insert(key.to_ascii_lowercase(), tree.clone());
        Ok(())
    }
    fn delete_tree(&mut self, key: &str) -> Result<()> {
        self.user.remove(&key.to_ascii_lowercase());
        Ok(())
    }
    fn notify_changed(&mut self) {
        self.notified += 1;
    }
}

#[cfg(windows)]
pub use win::WinRegistry;

#[cfg(windows)]
mod win {
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::*;
    use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};

    use super::*;

    /// Registry below `HKCU\<user_root>` (and read-only `HKLM\<machine_root>`). The default roots are the
    /// real class keys; a test passes its own scratch roots.
    pub struct WinRegistry {
        user_root: String,
        machine_root: String,
    }

    impl WinRegistry {
        /// The real per-user and machine class keys (`Software\Classes`).
        pub fn classes() -> Self {
            Self::with_roots(r"Software\Classes", r"Software\Classes")
        }
        pub fn with_roots(user_root: &str, machine_root: &str) -> Self {
            WinRegistry { user_root: user_root.into(), machine_root: machine_root.into() }
        }
        fn path(&self, hive: Hive, key: &str) -> (HKEY, String) {
            match hive {
                Hive::User => (HKEY_CURRENT_USER, format!("{}\\{}", self.user_root, key)),
                Hive::Machine => (HKEY_LOCAL_MACHINE, format!("{}\\{}", self.machine_root, key)),
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn from_wide(buf: &[u16]) -> String {
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..n])
    }

    fn read_key(root: HKEY, path: &str, depth: u32) -> Result<Option<Tree>> {
        if depth > 16 {
            return Err(format!("{path}: key tree too deep"));
        }
        let mut h: HKEY = null_mut();
        // WOW64 views are separate for HKLM; the 32-bit original lives in the 64-bit view of `Classes`.
        let rc = unsafe { RegOpenKeyExW(root, wide(path).as_ptr(), 0, KEY_READ, &mut h) };
        if rc == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if rc != ERROR_SUCCESS {
            return Err(format!("RegOpenKeyEx {path}: {rc}"));
        }
        let res = read_open(h, path, depth);
        unsafe { RegCloseKey(h) };
        res.map(Some)
    }

    fn read_open(h: HKEY, path: &str, depth: u32) -> Result<Tree> {
        let mut tree = Tree::default();
        let mut i = 0;
        loop {
            let mut name = vec![0u16; 16384];
            let mut nlen = name.len() as u32;
            let (mut ty, mut dlen) = (0u32, 0u32);
            let rc = unsafe {
                RegEnumValueW(h, i, name.as_mut_ptr(), &mut nlen, null_mut(), &mut ty, null_mut(), &mut dlen)
            };
            if rc == ERROR_NO_MORE_ITEMS {
                break;
            }
            if rc != ERROR_SUCCESS {
                return Err(format!("RegEnumValue {path}: {rc}"));
            }
            let mut data = vec![0u8; dlen as usize];
            let mut nlen = name.len() as u32;
            let mut dl = dlen;
            let rc = unsafe {
                RegEnumValueW(h, i, name.as_mut_ptr(), &mut nlen, null_mut(), &mut ty, data.as_mut_ptr(), &mut dl)
            };
            if rc != ERROR_SUCCESS {
                return Err(format!("RegEnumValue {path}: {rc}"));
            }
            data.truncate(dl as usize);
            let vname = from_wide(&name);
            let text = |d: &[u8]| {
                let u: Vec<u16> = d.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                from_wide(&u)
            };
            let v = match ty {
                REG_SZ => Value::Str(text(&data)),
                REG_EXPAND_SZ => Value::ExpandStr(text(&data)),
                REG_DWORD if data.len() == 4 => Value::Dword(u32::from_le_bytes(data[..4].try_into().unwrap())),
                _ => Value::Binary(data),
            };
            tree.values.insert(vname, v);
            i += 1;
        }
        let mut i = 0;
        loop {
            let mut name = vec![0u16; 512];
            let mut nlen = name.len() as u32;
            let rc = unsafe {
                RegEnumKeyExW(h, i, name.as_mut_ptr(), &mut nlen, null_mut(), null_mut(), null_mut(), null_mut())
            };
            if rc == ERROR_NO_MORE_ITEMS {
                break;
            }
            if rc != ERROR_SUCCESS {
                return Err(format!("RegEnumKeyEx {path}: {rc}"));
            }
            let child = from_wide(&name);
            if let Some(t) = read_key(h, &child, depth + 1)? {
                tree.children.insert(child, t);
            }
            i += 1;
        }
        Ok(tree)
    }

    fn write_key(root: HKEY, path: &str, tree: &Tree) -> Result<()> {
        let mut h: HKEY = null_mut();
        let rc = unsafe {
            RegCreateKeyExW(root, wide(path).as_ptr(), 0, null_mut(), 0, KEY_WRITE, null_mut(), &mut h, null_mut())
        };
        if rc != ERROR_SUCCESS {
            return Err(format!("RegCreateKeyEx {path}: {rc}"));
        }
        let mut result = Ok(());
        for (name, v) in &tree.values {
            let (ty, bytes): (u32, Vec<u8>) = match v {
                Value::Str(s) => (REG_SZ, wide(s).iter().flat_map(|c| c.to_le_bytes()).collect()),
                Value::ExpandStr(s) => (REG_EXPAND_SZ, wide(s).iter().flat_map(|c| c.to_le_bytes()).collect()),
                Value::Dword(d) => (REG_DWORD, d.to_le_bytes().to_vec()),
                Value::Binary(b) => (REG_BINARY, b.clone()),
            };
            let rc = unsafe { RegSetValueExW(h, wide(name).as_ptr(), 0, ty, bytes.as_ptr(), bytes.len() as u32) };
            if rc != ERROR_SUCCESS {
                result = Err(format!("RegSetValueEx {path}\\{name}: {rc}"));
                break;
            }
        }
        if result.is_ok() {
            for (child, t) in &tree.children {
                result = write_key(h, child, t);
                if result.is_err() {
                    break;
                }
            }
        }
        unsafe { RegCloseKey(h) };
        result
    }

    impl Registry for WinRegistry {
        fn read_tree(&self, hive: Hive, key: &str) -> Result<Option<Tree>> {
            let (root, path) = self.path(hive, key);
            read_key(root, &path, 0)
        }

        fn write_tree(&mut self, key: &str, tree: &Tree) -> Result<()> {
            let (root, path) = self.path(Hive::User, key);
            self.delete_tree(key)?;
            write_key(root, &path, tree)
        }

        fn delete_tree(&mut self, key: &str) -> Result<()> {
            let (root, path) = self.path(Hive::User, key);
            let rc = unsafe { RegDeleteTreeW(root, wide(&path).as_ptr()) };
            if rc == ERROR_SUCCESS || rc == ERROR_FILE_NOT_FOUND { Ok(()) } else { Err(format!("RegDeleteTree {path}: {rc}")) }
        }

        fn notify_changed(&mut self) {
            if self.user_root == r"Software\Classes" {
                unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
            }
        }
    }

    /// Removes a whole scratch root below HKCU (test helper; refuses anything but `Software\tmnf-rust-test*`).
    pub fn delete_scratch_root(root: &str) -> Result<()> {
        if !root.to_ascii_lowercase().starts_with(r"software\tmnf-rust-test") {
            return Err(format!("refusing to delete {root}"));
        }
        let rc = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(root).as_ptr()) };
        if rc == ERROR_SUCCESS || rc == ERROR_FILE_NOT_FOUND { Ok(()) } else { Err(format!("RegDeleteTree {root}: {rc}")) }
    }
}

#[cfg(windows)]
pub use win::delete_scratch_root;
