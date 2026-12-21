-- FileCast plugin for Yazi (25.5+)
-- Keymap example (~/.config/yazi/keymap.toml):
--   [[mgr.prepend_keymap]]
--   on   = [ "c", "f" ]
--   run  = "plugin filecast"
--   desc = "Convert with FileCast"

local get_paths = ya.sync(function()
	local paths = {}
	for _, url in pairs(cx.active.selected) do
		paths[#paths + 1] = tostring(url)
	end
	if #paths == 0 and cx.active.current.hovered then
		paths[#paths + 1] = tostring(cx.active.current.hovered.url)
	end
	return paths
end)

return {
	entry = function()
		local paths = get_paths()
		if #paths == 0 then
			return
		end
		local bin = os.getenv("HOME") .. "/.local/bin/filecast"
		local cmd = Command(bin):arg("show")
		for _, p in ipairs(paths) do
			cmd = cmd:arg(p)
		end
		cmd:spawn()
	end,
}
