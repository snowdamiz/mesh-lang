pub fn reserve_budget(limit :: Int, used :: Int, bytes :: Int) -> Int do
  if limit < 0 || used < 0 || bytes < 0 || bytes > limit do
    -1
  else if used > limit - bytes do
    -1
  else
    used + bytes
  end
end
