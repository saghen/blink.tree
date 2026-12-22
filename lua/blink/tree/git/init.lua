local Git = {}

local STATUS_HL = {
  staged = 'BlinkTreeGitStaged',
  modified = 'BlinkTreeGitModified',
  renamed = 'BlinkTreeGitRenamed',
  added = 'BlinkTreeGitAdded',
  conflict = 'BlinkTreeGitConflict',
  untracked = 'BlinkTreeGitUntracked',
}

--- @param status? string
--- @return string?
function Git.get_hl_for_status(status)
  if status == nil then return nil end
  return STATUS_HL[status]
end

return Git
