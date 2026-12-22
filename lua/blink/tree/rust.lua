--- @class blink.tree.DirEntry
--- @field name string
--- @field is_dir boolean

--- @class blink.tree.Events
--- @field dirs? table<string, blink.tree.DirEntry[]>
--- @field git_status? table<string, string>
--- @field git_version integer

--- @class blink.tree.RustBackend
--- @field open fun(root_path: string): integer, integer?
--- @field close fun(id: integer)
--- @field watch_dir fun(id: integer, dir_path: string): blink.tree.DirEntry[]
--- @field unwatch_dir fun(id: integer, dir_path: string)
--- @field refresh_git fun(id: integer)
--- @field refresh_all fun(id: integer)
--- @field take_events fun(id: integer): blink.tree.Events

local project_root = vim.fn.fnamemodify(debug.getinfo(1, 'S').source:sub(2), ':h:h:h:h')
local native = require('blink.lib.native')
--- @type blink.tree.RustBackend
local rust = native.load('blink_tree_backend', native.try_git_commit(project_root))
return rust
