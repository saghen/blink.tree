use mlua::prelude::*;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
}

impl IntoLua for DirEntry {
    fn into_lua(self, lua: &Lua) -> LuaResult<LuaValue> {
        let tbl = lua.create_table_with_capacity(0, 2)?;
        tbl.set("name", self.name)?;
        tbl.set("is_dir", self.is_dir)?;
        Ok(LuaValue::Table(tbl))
    }
}

pub fn scan_dir(path: &Path) -> Vec<DirEntry> {
    let Ok(read_dir) = std::fs::read_dir(path) else {
        return Vec::new();
    };

    let mut entries = Vec::new();
    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_dir = match entry.file_type() {
            Ok(ft) if ft.is_dir() => true,
            Ok(ft) if ft.is_symlink() => std::fs::metadata(entry.path())
                .map(|m| m.is_dir())
                .unwrap_or(false),
            _ => false,
        };
        entries.push(DirEntry { name, is_dir });
    }

    // Sort directories first, then case-insensitive name (matches blink.tree sorting)
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });

    entries
}
