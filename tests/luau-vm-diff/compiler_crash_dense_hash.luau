-- Regression test for null-pointer SIGSEGV in luaur-compiler's
-- Compiler::try_compile_unrolled_for (which previously dereferenced
-- self.builtins_fold while null whenever getfenv/setfenv was used).
-- Originally kept as compiler-crash-dense-hash.luau.txt.
local function all(...)
end
for n = 0, 3 do
end
local function around(n)
end
for level = 1, 3 do
  print(all(pcall(function() return level end)))
end
print(all(xpcall(function() return math.floor("bad") end, function(m)
end)))
local function fenv1() return getfenv(1) == getfenv(0) end
print(fenv1())
