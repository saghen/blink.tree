local uv = vim.uv
local rust = require('blink.tree.rust')

local Backend = {}

--- @param root_path string
--- @param on_git_change fun(git_status: table<string, string>)
function Backend.new(root_path, on_git_change)
  local self = setmetatable({}, { __index = Backend })
  self.root_path = root_path
  self.on_git_change = on_git_change
  self.dir_callbacks = {}
  self.destroyed = false

  local id, wake_fd = rust.open(root_path)
  self.id = id

  local function drain()
    if self.destroyed then return end
    local events = rust.take_events(self.id)

    if events.dirs then
      for dir_path, entries in pairs(events.dirs) do
        local cb = self.dir_callbacks[dir_path]
        if cb then cb(entries) end
      end
    end

    if events.git_status and self.on_git_change then
      self.on_git_change(events.git_status)
    end
  end

  if wake_fd ~= nil then
    local pipe = uv.new_pipe(false)
    if pipe then
      pipe:open(wake_fd)
      pipe:read_start(function(err, data)
        if err or not data then return end
        vim.schedule(drain)
      end)
      self.wake_pipe = pipe
    end
  else
    -- Fallback for platforms without pipe fd wake-up (e.g. Windows)
    local timer = uv.new_timer()
    if timer then
      timer:start(100, 100, vim.schedule_wrap(drain))
      self.poll_timer = timer
    end
  end

  return self
end

--- Starts watching `dir_path`, invokes `callback(entries)` with initial entries,
--- and calls `callback(entries)` whenever the directory changes.
--- Returns an unsubscribe function.
--- @param dir_path string
--- @param callback fun(entries: blink.tree.DirEntry[])
--- @return fun()
function Backend:watch_dir(dir_path, callback)
  if self.destroyed then
    callback({})
    return function() end
  end

  self.dir_callbacks[dir_path] = callback
  local entries = rust.watch_dir(self.id, dir_path)
  callback(entries)

  return function()
    if self.dir_callbacks[dir_path] == callback then
      self.dir_callbacks[dir_path] = nil
      if not self.destroyed then rust.unwatch_dir(self.id, dir_path) end
    end
  end
end

function Backend:refresh_git()
  if not self.destroyed then rust.refresh_git(self.id) end
end

function Backend:refresh_all()
  if not self.destroyed then rust.refresh_all(self.id) end
end

function Backend:destroy()
  if self.destroyed then return end
  self.destroyed = true
  self.dir_callbacks = {}

  if self.wake_pipe then
    self.wake_pipe:read_stop()
    if not self.wake_pipe:is_closing() then self.wake_pipe:close() end
    self.wake_pipe = nil
  end

  if self.poll_timer then
    self.poll_timer:stop()
    if not self.poll_timer:is_closing() then self.poll_timer:close() end
    self.poll_timer = nil
  end

  rust.close(self.id)
end

return Backend
