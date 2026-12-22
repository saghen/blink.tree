use mlua::prelude::*;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};

use fs::DirEntry;
use watcher::TreeInstance;

pub mod fs;
pub mod git;
pub mod wake;
pub mod watcher;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static INSTANCES: LazyLock<Mutex<HashMap<u64, TreeInstance>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn get_instances<'a>() -> MutexGuard<'a, HashMap<u64, TreeInstance>> {
    INSTANCES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn open(_lua: &Lua, (root_path,): (String,)) -> LuaResult<(u64, Option<i32>)> {
    let path = PathBuf::from(root_path);
    let (instance, wake_fd) = TreeInstance::open(path).map_err(LuaError::external)?;
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    get_instances().insert(id, instance);
    Ok((id, wake_fd))
}

fn close(_lua: &Lua, (id,): (u64,)) -> LuaResult<()> {
    let instance = get_instances().remove(&id);
    if let Some(mut inst) = instance {
        inst.shutdown();
    }
    Ok(())
}

fn watch_dir(_lua: &Lua, (id, dir_path): (u64, String)) -> LuaResult<Vec<DirEntry>> {
    let instances = get_instances();
    let Some(inst) = instances.get(&id) else {
        return Ok(Vec::new());
    };
    Ok(inst.watch_dir(PathBuf::from(dir_path)))
}

fn unwatch_dir(_lua: &Lua, (id, dir_path): (u64, String)) -> LuaResult<()> {
    let instances = get_instances();
    if let Some(inst) = instances.get(&id) {
        inst.unwatch_dir(PathBuf::from(dir_path));
    }
    Ok(())
}

fn refresh_git(_lua: &Lua, (id,): (u64,)) -> LuaResult<()> {
    let instances = get_instances();
    if let Some(inst) = instances.get(&id) {
        inst.refresh_git();
    }
    Ok(())
}

fn refresh_all(_lua: &Lua, (id,): (u64,)) -> LuaResult<()> {
    let instances = get_instances();
    if let Some(inst) = instances.get(&id) {
        inst.refresh_all();
    }
    Ok(())
}

fn take_events(lua: &Lua, (id,): (u64,)) -> LuaResult<LuaTable> {
    let result = lua.create_table_with_capacity(0, 3)?;
    let instances = get_instances();
    let Some(inst) = instances.get(&id) else {
        result.set("git_version", 0u64)?;
        return Ok(result);
    };

    let taken = inst.take_events();
    drop(instances);

    if !taken.dirs.is_empty() {
        let dirs_tbl = lua.create_table_with_capacity(0, taken.dirs.len())?;
        for (dir_path, entries) in taken.dirs {
            dirs_tbl.set(dir_path, entries)?;
        }
        result.set("dirs", dirs_tbl)?;
    }

    if let Some(status) = taken.git_status {
        let git_tbl = lua.create_table_with_capacity(0, status.len())?;
        for (path, st) in status {
            git_tbl.set(path, st)?;
        }
        result.set("git_status", git_tbl)?;
    }

    result.set("git_version", taken.git_version)?;
    Ok(result)
}

// NOTE: skip_memory_check greatly improves performance
// https://github.com/mlua-rs/mlua/issues/318
#[mlua::lua_module(skip_memory_check)]
fn blink_tree_backend(lua: &Lua) -> LuaResult<LuaTable> {
    // panics throw a lua error, add a hook so we don't also println them
    std::panic::set_hook(Box::new(|_| {}));

    let exports = lua.create_table()?;
    exports.set("open", lua.create_function(open)?)?;
    exports.set("close", lua.create_function(close)?)?;
    exports.set("watch_dir", lua.create_function(watch_dir)?)?;
    exports.set("unwatch_dir", lua.create_function(unwatch_dir)?)?;
    exports.set("refresh_git", lua.create_function(refresh_git)?)?;
    exports.set("refresh_all", lua.create_function(refresh_all)?)?;
    exports.set("take_events", lua.create_function(take_events)?)?;
    Ok(exports)
}
